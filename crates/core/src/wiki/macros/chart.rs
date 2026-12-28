//! Charts of a table: the ones of today, which point to a table elsewhere on the page, and the old
//! macro, which has its tables in it.

use serde_json::{Value, json};

use super::out::words;
use super::{
    About, Around, Cell, File, Group, Out, ParamKind as Is, Params, Table, TableRow, convert, param,
};
use crate::{
    adf::{self, Block, Inline, Macro},
    store::StoreError,
};

const KINDS: &[(&str, &str)] = &[
    ("pie", "Pie"),
    ("bar", "Bar"),
    ("line", "Line"),
    ("area", "Area"),
    ("scatter", "Scatter"),
];

pub(super) const FILE: File = File {
    about: &[About {
        key: "chart",
        name: "Chart",
        group: Group::Data,
        params: &[
            param("type", "Type", Is::Choice(KINDS)).or("pie"),
            param("title", "Chart title", Is::Text),
            param("subTitle", "Chart subtitle", Is::Text),
            param("xLabel", "Name of the horizontal axis", Is::Text),
            param("yLabel", "Name of the vertical axis", Is::Text),
            param("legend", "Show legend", Is::Switch).or("true"),
            param(
                "dataOrientation",
                "Series are",
                Is::Choice(&[("horizontal", "Rows"), ("vertical", "Columns")]),
            )
            .or("horizontal"),
            param(
                "orientation",
                "Direction",
                Is::Choice(&[("vertical", "Upright"), ("horizontal", "Sideways")]),
            )
            .or("vertical"),
            param("stacked", "Stacked values", Is::Switch).or("false"),
            param("showShapes", "Show points", Is::Switch).or("true"),
            param(
                "dataDisplay",
                "Show the table",
                Is::Choice(&[
                    ("false", "No"),
                    ("before", "Above the chart"),
                    ("after", "Below the chart"),
                ]),
            )
            .or("false"),
            param("colors", "Colours", Is::Text),
            param("height", "Height in pixels", Is::Number { most: None }).or("300"),
            param("tables", "Tables", Is::Text),
            param("columns", "Columns", Is::Text),
            param("language", "Language of the numbers", Is::Text),
        ],
        // The editor makes a chart from a table, which is another kind.
        can_insert: false,
    }],
    work_out: old,
};

/// A chart draws no more rows of a table than this. Nobody can tell more apart.
const MOST: usize = 500;
/// The widest table that is read. Only a damaged one has more columns.
const WIDEST: usize = 200;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Bar,
    Line,
    Area,
    Pie,
    Scatter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Above,
    Below,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LegendAt {
    Top,
    Left,
    Right,
    Bottom,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Series {
    pub name: String,
    /// What the writer chose, as red, green and blue.
    pub colour: Option<[u8; 3]>,
    /// One per place. `None` where the table has nothing, or no number.
    pub values: Vec<Option<f64>>,
}

/// A chart, ready to draw.
#[derive(Clone)]
#[cfg_attr(test, derive(Debug))]
pub struct Chart {
    pub shape: Shape,
    pub title: Option<String>,
    pub subtitle: Option<String>,
    pub x_label: Option<String>,
    pub y_label: Option<String>,
    /// The names below the bars or points, or of the slices.
    pub places: Vec<String>,
    /// What `places` are, from the head of the table.
    pub what: String,
    /// The numbers across, for a [`Shape::Scatter`].
    pub xs: Vec<f64>,
    /// A pie has one.
    pub series: Vec<Series>,
    /// `None` hides it.
    pub legend: Option<LegendAt>,
    pub is_stacked: bool,
    pub is_sideways: bool,
    pub has_points: bool,
    pub is_smooth: bool,
    pub height: f32,
    /// What all numbers are, such as "%" or "€".
    pub unit: Option<String>,
    /// How many cells have something that isn't a number.
    pub unread: usize,
    /// There are more rows than [`Chart::places`].
    pub more: bool,
    /// Where its own table stands, and that table.
    pub shown: Option<(Side, Vec<Block>)>,
}

impl Chart {
    /// Such as "Bar chart, Sales per region".
    pub fn name(&self) -> String {
        let kind = match self.shape {
            Shape::Bar => "Bar chart",
            Shape::Line => "Line chart",
            Shape::Area => "Area chart",
            Shape::Pie => "Pie chart",
            Shape::Scatter => "Scatter chart",
        };
        match &self.title {
            Some(title) => format!("{kind}, {title}"),
            None => kind.into(),
        }
    }

    /// The same numbers in rows, for who can't see a chart.
    pub fn table(&self) -> Table {
        let first = match self.what.is_empty() {
            true => "Name".into(),
            false => self.what.clone(),
        };
        let names = self.series.iter().map(|it| it.name.clone());
        let rows = self.places.iter().enumerate().map(|(at, place)| {
            let amounts = self.series.iter().map(|it| Cell::Amount {
                value: it.values.get(at).copied().flatten(),
                unit: self.unit.clone(),
            });
            TableRow {
                id: at as u64,
                address: String::new(),
                cells: [Cell::Title(place.clone())]
                    .into_iter()
                    .chain(amounts)
                    .collect(),
            }
        });
        Table {
            name: self.name(),
            columns: [first].into_iter().chain(names).collect(),
            rows: rows.collect(),
            page: 20,
            more: false,
            search: Default::default(),
            files: None,
            gaps: self.more.then_some("Only the first 500 rows are here."),
            empty: "This chart has no numbers.",
        }
    }
}

/// With thousands apart and at most two decimals, "1,204.5", and its unit.
pub fn written(value: f64, unit: Option<&str>) -> String {
    let hundredths = (value.abs() * 100.).round();
    let whole = format!("{:.0}", (hundredths / 100.).floor());
    let mut text = String::new();
    for (at, digit) in whole.chars().enumerate() {
        if at > 0 && (whole.len() - at).is_multiple_of(3) {
            text.push(',');
        }
        text.push(digit);
    }
    let rest = hundredths % 100.;
    if rest > 0. {
        text += format!(".{rest:02.0}").trim_end_matches('0');
    }
    let sign = if value < 0. && hundredths > 0. {
        "-"
    } else {
        ""
    };
    match unit {
        Some("%") => format!("{sign}{text}%"),
        // A sign stands against the number, and a code such as EUR apart.
        Some(unit) if unit.chars().count() == 1 => format!("{sign}{unit}{text}"),
        Some(unit) => format!("{sign}{unit} {text}"),
        None => format!("{sign}{text}"),
    }
}

/// Which sign comes before the decimals in a table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Decimal {
    Point,
    Comma,
}

/// A number as someone wrote it, before anyone knows what `1.300` means.
struct Raw {
    digits: String,
    is_negative: bool,
    unit: Option<String>,
}

const MONEY: &str = "$€£¥₹₩₽₺₪₫฿₴₦₱₡₲₵₸₿¢";

impl Raw {
    /// `None` for anything with other words in it, such as "10 apples".
    fn read(text: &str) -> Option<Raw> {
        let mut text = text.trim();
        let mut is_negative = false;
        let mut unit: Option<String> = None;
        // The way bookkeepers write less than nothing.
        if let Some(inside) = text.strip_prefix('(').and_then(|it| it.strip_suffix(')')) {
            (text, is_negative) = (inside.trim(), true);
        }
        loop {
            let before = text;
            for minus in ['-', '−', '–'] {
                if let Some(rest) = text.strip_prefix(minus) {
                    if is_negative {
                        return None;
                    }
                    (text, is_negative) = (rest.trim_start(), true);
                }
            }
            text = text.strip_prefix('+').unwrap_or(text).trim_start();
            if let Some((rest, found)) = without_unit(text) {
                if unit.is_some() {
                    return None;
                }
                (text, unit) = (rest, Some(found));
            }
            if text == before {
                break;
            }
        }
        let is_number = |it: char| it.is_ascii_digit() || ".,'’".contains(it) || it.is_whitespace();
        let has_all = text.contains(|it: char| it.is_ascii_digit()) && text.chars().all(is_number);
        has_all.then(|| Raw {
            digits: text.into(),
            is_negative,
            unit,
        })
    }

    /// The way of writing that only fits this number, when it says so.
    fn says(&self) -> Option<Decimal> {
        let (points, commas) = (self.count('.'), self.count(','));
        let of = |is_point: bool| match is_point {
            true => Decimal::Point,
            false => Decimal::Comma,
        };
        match (points, commas) {
            (0, 0) => None,
            (1.., 1..) => Some(of(self.digits.rfind('.') > self.digits.rfind(','))),
            // Several of one are thousands, so the other is for decimals.
            (2.., 0) => Some(Decimal::Comma),
            (0, 2..) => Some(Decimal::Point),
            _ if self.is_open() => None,
            _ => Some(of(points == 1)),
        }
    }

    fn count(&self, sign: char) -> usize {
        self.digits.matches(sign).count()
    }

    /// One sign with three digits behind it, such as `1.300`.
    fn is_open(&self) -> bool {
        let Some((before, after)) = self.digits.split_once(['.', ',']) else {
            return false;
        };
        let is_all = |text: &str| text.bytes().all(|it| it.is_ascii_digit());
        let fits = (1..=3).contains(&before.len()) && !before.starts_with('0');
        fits && after.len() == 3 && is_all(before) && is_all(after)
    }

    /// `decimal` is `None` when nothing in the table tells, and then `1.300` is a thousand.
    fn value(&self, decimal: Option<Decimal>) -> Option<f64> {
        let decimal = match self.says() {
            None if self.is_open() => decimal,
            own => own,
        };
        let decimal = decimal.map(|it| match it {
            Decimal::Point => '.',
            Decimal::Comma => ',',
        });
        let (whole, rest) = match decimal.and_then(|it| self.digits.split_once(it)) {
            Some((whole, rest)) => (whole, rest),
            None => (&*self.digits, ""),
        };
        let groups: Vec<&str> = whole.split(|it: char| !it.is_ascii_digit()).collect();
        // "3 4" and "12,34,5" are no numbers. India writes 12,34,567.
        if let [first, between @ .., last] = &groups[..]
            && !((1..=3).contains(&first.len())
                && between.iter().all(|it| (2..=3).contains(&it.len()))
                && last.len() == 3)
        {
            return None;
        }
        if !rest.bytes().all(|it| it.is_ascii_digit()) {
            return None;
        }
        let digits = groups.concat();
        let value: f64 = format!("{}.{}", zero(&digits), zero(rest)).parse().ok()?;
        let value = if self.is_negative { -value } else { value };
        value.is_finite().then_some(value)
    }
}

fn zero(digits: &str) -> &str {
    if digits.is_empty() { "0" } else { digits }
}

/// The text without a currency or percent at one of its ends, and which that was.
fn without_unit(text: &str) -> Option<(&str, String)> {
    let is_sign = |it: char| it == '%' || MONEY.contains(it);
    if let Some(first) = text.chars().next().filter(|it| is_sign(*it)) {
        return Some((text[first.len_utf8()..].trim_start(), first.into()));
    }
    if let Some(last) = text.chars().next_back().filter(|it| is_sign(*it)) {
        let end = text.len() - last.len_utf8();
        return Some((text[..end].trim_end(), last.into()));
    }
    // Such as EUR.
    let is_code = |it: &str| it.len() == 3 && it.bytes().all(|it| it.is_ascii_uppercase());
    let (first, last) = (text.get(..3), text.len().checked_sub(3));
    if let Some(code) = first.filter(|it| is_code(it)) {
        return Some((text[3..].trim_start(), code.into()));
    }
    let end = last.filter(|it| text.is_char_boundary(*it))?;
    is_code(&text[end..]).then(|| (text[..end].trim_end(), text[end..].into()))
}

/// What someone chose for a chart of today.
#[derive(Clone, Debug, PartialEq)]
pub struct Setup {
    /// A bar, line or pie.
    pub shape: Shape,
    /// The column with the names below the bars or points, or of the slices.
    pub names: usize,
    /// The columns with the numbers. A pie draws only the first.
    pub series: Vec<usize>,
    /// Their colours, such as `#1d7afc`. Shorter when the last ones have none.
    pub colours: Vec<Option<String>>,
    /// Rows with the same name become one.
    pub adds_up: bool,
    pub title: String,
    pub x_label: String,
    pub y_label: String,
    /// `None` hides it.
    pub legend: Option<LegendAt>,
    pub is_sideways: bool,
    pub has_points: bool,
    pub is_smooth: bool,
    pub height: f32,
}

/// Where the settings are in the parameters of a chart.
const DATA: [&str; 2] = ["chartGroup", "dataTab"];
const STYLE: [&str; 3] = ["chartGroup", "customizeTab", "styleField"];
const TITLES: [&str; 3] = ["chartGroup", "customizeTab", "titlesField"];
const LEGEND: [&str; 3] = ["chartGroup", "customizeTab", "legendField"];

fn at<'a>(raw: &'a Value, path: &[&str]) -> &'a Value {
    path.iter().fold(raw, |value, name| &value[*name])
}

/// Changes one setting. Whatever else is there stays, and null takes it away. No group is left
/// empty: Confluence saves `{}` as `""`, which would count as something it changed.
fn put(raw: &mut Value, path: &[&str], name: &str, value: Value) {
    if !raw.is_object() {
        if value.is_null() {
            return;
        }
        *raw = json!({});
    }
    let Some(group) = raw.as_object_mut() else {
        return;
    };
    let Some((first, rest)) = path.split_first() else {
        match value {
            Value::Null => _ = group.remove(name),
            value => _ = group.insert(name.to_string(), value),
        }
        return;
    };
    let next = group.entry(*first).or_insert(Value::Null);
    put(next, rest, name, value);
    if next.is_null() || next.as_object().is_some_and(|it| it.is_empty()) {
        group.remove(*first);
    }
}

fn colour_key(at: usize) -> String {
    format!("colorLinear{}", at + 1)
}

impl Setup {
    fn read(raw: &Value, texts: &Texts) -> Setup {
        let [data, style] = [at(raw, &DATA), at(raw, &STYLE)];
        let [titles, legend] = [at(raw, &TITLES), at(raw, &LEGEND)];
        let column = |value: &Value| {
            let at = number(value).filter(|it| *it >= 0.)? as usize;
            (at < texts.width()).then_some(at)
        };
        let names = column(&data["xAxisIdxField"]).unwrap_or(0);
        let chosen = match &data["yAxisIdxField"] {
            Value::Array(all) => Some(all.iter().filter_map(column).collect()),
            Value::Null => None,
            one => Some(column(one).into_iter().collect()),
        };
        // Nobody chose yet: every column with numbers.
        let series: Vec<usize> = chosen.unwrap_or_else(|| texts.with_numbers(names));
        let colour = |at| style[colour_key(at)].as_str().map(String::from);
        // As it is written, because someone can be typing: the next word comes after the space.
        let words = |value: &Value| match value.as_str() {
            Some(it) => it.to_string(),
            None => text(value).unwrap_or_default(),
        };
        Setup {
            shape: match raw["chartType"].as_str().unwrap_or("BAR") {
                "LINE" => Shape::Line,
                "PIE" => Shape::Pie,
                _ => Shape::Bar,
            },
            names,
            colours: (0..series.len()).map(colour).collect(),
            series,
            adds_up: data["aggregateData"] == true,
            title: words(&titles["chartTitle"]),
            x_label: words(&titles["xLabel"]),
            y_label: words(&titles["yLabel"]),
            legend: (legend["showLegend"] != false).then(|| {
                match legend["legendPosition"].as_str() {
                    Some("left") => LegendAt::Left,
                    Some("right") => LegendAt::Right,
                    Some("bottom") => LegendAt::Bottom,
                    _ => LegendAt::Top,
                }
            }),
            is_sideways: style["orientation"] == "horizontal",
            has_points: style["showPoints"] == true,
            is_smooth: style["smooth"] == true,
            height: height(number(&style["height"]), 350.),
        }
    }

    /// Writes down what is other than before. The rest stays as Confluence wrote it.
    fn write(&self, was: &Setup, raw: &mut Value) {
        let words = |it: &str| {
            if it.is_empty() {
                Value::Null
            } else {
                json!(it)
            }
        };
        if self.shape != was.shape {
            let kind = match self.shape {
                Shape::Line => "LINE",
                Shape::Pie => "PIE",
                _ => "BAR",
            };
            put(raw, &[], "chartType", kind.into());
        }
        if self.names != was.names {
            put(raw, &DATA, "xAxisIdxField", self.names.to_string().into());
        }
        if self.series != was.series {
            let all: Vec<_> = self.series.iter().map(usize::to_string).collect();
            put(raw, &DATA, "yAxisIdxField", all.into());
        }
        if self.colours != was.colours {
            for at in 0..self.colours.len().max(was.colours.len()) {
                let colour = self.colours.get(at).cloned().flatten();
                put(raw, &STYLE, &colour_key(at), json!(colour));
            }
        }
        if self.adds_up != was.adds_up {
            put(raw, &DATA, "aggregateData", self.adds_up.into());
        }
        for (name, now, before) in [
            ("chartTitle", &self.title, &was.title),
            ("xLabel", &self.x_label, &was.x_label),
            ("yLabel", &self.y_label, &was.y_label),
        ] {
            if now != before {
                put(raw, &TITLES, name, words(now));
            }
        }
        if self.legend != was.legend {
            put(raw, &LEGEND, "showLegend", self.legend.is_some().into());
            if let Some(side) = self.legend {
                let side = match side {
                    LegendAt::Top => "top",
                    LegendAt::Left => "left",
                    LegendAt::Right => "right",
                    LegendAt::Bottom => "bottom",
                };
                put(raw, &LEGEND, "legendPosition", side.into());
            }
        }
        if self.is_sideways != was.is_sideways {
            let side = if self.is_sideways {
                "horizontal"
            } else {
                "vertical"
            };
            put(raw, &STYLE, "orientation", side.into());
        }
        for (name, now, before) in [
            ("showPoints", self.has_points, was.has_points),
            ("smooth", self.is_smooth, was.is_smooth),
        ] {
            if now != before {
                put(raw, &STYLE, name, now.into());
            }
        }
        if self.height != was.height {
            let height = height(Some(self.height.into()), 350.).round();
            put(raw, &STYLE, "height", height.to_string().into());
        }
    }
}

/// The words of a cell, and how many places it takes.
pub(crate) struct CellText {
    pub text: String,
    pub header: bool,
    pub columns: u16,
    pub rows: u16,
}

impl CellText {
    fn of(cell: &adf::Cell) -> CellText {
        CellText {
            text: words(&cell.blocks),
            header: cell.header,
            columns: cell.columns,
            rows: cell.rows,
        }
    }

    /// Of blocks as JSON.
    pub(crate) fn words(blocks: &Value) -> String {
        words(&adf::read(&json!({"type": "doc", "content": blocks})))
    }
}

/// The settings of a chart that is in a document now, with the table it draws, as JSON.
pub(crate) struct OfTable(Texts);

impl OfTable {
    pub(crate) fn new(table: &Value) -> Option<OfTable> {
        let blocks = adf::read(&json!({"type": "doc", "content": [table]}));
        match blocks.first() {
            Some(Block::Table { rows, .. }) => Some(OfTable(Texts::of(rows))),
            _ => None,
        }
    }

    pub(crate) fn of_cells(rows: &[Vec<CellText>]) -> OfTable {
        OfTable(Texts::of_cells(rows))
    }

    pub(crate) fn heads(&self) -> Vec<String> {
        (0..self.0.width()).map(|at| self.0.head(at)).collect()
    }

    pub(crate) fn setup(&self, raw: &Value) -> Setup {
        Setup::read(raw, &self.0)
    }

    pub(crate) fn change(&self, raw: &mut Value, to: &Setup) {
        to.write(&Setup::read(raw, &self.0), raw);
    }

    pub(crate) fn chart(&self, raw: &Value) -> Chart {
        of_today(raw, &self.0)
    }

    /// The settings that a new chart starts with. All of them are written down, so that Confluence
    /// draws the same.
    pub(crate) fn new_chart(&self) -> Value {
        let mut series = self.0.with_numbers(0);
        if series.is_empty() && self.0.width() > 1 {
            series.push(1);
        }
        let series: Vec<_> = series.iter().map(usize::to_string).collect();
        json!({
            "chartType": "BAR",
            "chartGroup": {
                "dataTab": {"xAxisIdxField": "0", "yAxisIdxField": series, "aggregateData": false},
                "customizeTab": {
                    "styleField": {"height": "350", "orientation": "vertical"},
                    "legendField": {"showLegend": true, "legendPosition": "top"},
                },
            },
        })
    }
}

/// Columns of the table got another place, or went away. The chart goes on with the same ones.
pub(crate) fn follow(raw: &mut Value, to: &dyn Fn(usize) -> Option<usize>) {
    let place = |value: &Value| number(value).filter(|it| *it >= 0.).map(|it| it as usize);
    let written = |at: usize| Value::from(at.to_string());
    let names = &at(raw, &DATA)["xAxisIdxField"];
    // Without one, the first column has the names.
    let (is_written, names) = (!names.is_null(), place(names).unwrap_or(0));
    let new = to(names).unwrap_or(0);
    if is_written || new != 0 {
        put(raw, &DATA, "xAxisIdxField", written(new));
    }
    match at(raw, &DATA)["yAxisIdxField"].clone() {
        Value::Array(all) => {
            let old = all.iter().filter_map(place).enumerate();
            let stays: Vec<_> = old.filter_map(|(at, it)| Some((at, to(it)?))).collect();
            let style = at(raw, &STYLE).clone();
            if stays.len() < all.len() {
                for new in 0..all.len() {
                    let colour = stays
                        .get(new)
                        .map(|(old, _)| style[colour_key(*old)].clone());
                    put(raw, &STYLE, &colour_key(new), colour.unwrap_or_default());
                }
            }
            // Without any it draws all columns with numbers.
            let all: Vec<_> = stays.iter().map(|(_, new)| written(*new)).collect();
            let all = if all.is_empty() {
                Value::Null
            } else {
                all.into()
            };
            put(raw, &DATA, "yAxisIdxField", all);
        }
        // ponytail: with colours but without chosen columns, a deleted column shifts the colours. It
        // takes the texts of the table to know which ones have numbers.
        Value::Null => {}
        one => {
            let new = place(&one).and_then(to).map(written);
            put(raw, &DATA, "yAxisIdxField", new.unwrap_or_default());
        }
    }
}

/// A table as texts, with a cell that takes several places in each of them.
struct Texts {
    rows: Vec<Vec<String>>,
    /// Its first row says what the columns are.
    has_head: bool,
}

impl Texts {
    fn of(rows: &[Vec<adf::Cell>]) -> Texts {
        let rows = rows
            .iter()
            .map(|row| row.iter().map(CellText::of).collect());
        Texts::of_cells(&rows.collect::<Vec<_>>())
    }

    fn of_cells(rows: &[Vec<CellText>]) -> Texts {
        let mut all: Vec<Vec<Option<String>>> = vec![Vec::new(); rows.len()];
        for (y, row) in rows.iter().enumerate() {
            let mut x = 0;
            for cell in row {
                while all[y].get(x).is_some_and(Option::is_some) {
                    x += 1;
                }
                let text = &cell.text;
                let below = usize::from(cell.rows.max(1)).min(rows.len() - y);
                let beside = usize::from(cell.columns.max(1)).min(WIDEST.saturating_sub(x));
                for line in &mut all[y..y + below] {
                    if line.len() < x + beside {
                        line.resize(x + beside, None);
                    }
                    line[x..x + beside].fill(Some(text.clone()));
                }
                x += beside;
            }
        }
        let width = all.iter().map(Vec::len).max().unwrap_or(0);
        let filled = all.into_iter().map(|row| {
            let mut row: Vec<String> = row.into_iter().map(Option::unwrap_or_default).collect();
            row.resize(width, String::new());
            row
        });
        let rows_of: Vec<_> = filled.collect();
        // A first column of heads says nothing about the row.
        let mut first = rows.first().into_iter().flatten().skip(1);
        let has_numbers = rows_of.first().is_some_and(|row| {
            let mut cells = row.iter().skip(1);
            cells.any(|it| Raw::read(it).is_some())
        });
        Texts {
            has_head: first.any(|it| it.header) || !has_numbers,
            rows: rows_of,
        }
    }

    fn width(&self) -> usize {
        self.rows.first().map_or(0, Vec::len)
    }

    /// The rows without the head.
    fn body(&self) -> &[Vec<String>] {
        &self.rows[usize::from(self.has_head).min(self.rows.len())..]
    }

    fn head(&self, column: usize) -> String {
        let own = self.rows.first().filter(|_| self.has_head);
        let own = own.and_then(|row| row.get(column)).cloned();
        own.filter(|it| !it.is_empty())
            .unwrap_or_else(|| format!("Column {}", column + 1))
    }

    /// The columns with a number in them, next to the one with names.
    fn with_numbers(&self, names: usize) -> Vec<usize> {
        let has_numbers = |at: &usize| {
            let mut cells = self.body().iter().filter_map(|row| row.get(*at));
            cells.any(|it| Raw::read(it).is_some())
        };
        let all = (0..self.width()).filter(|at| *at != names);
        all.filter(has_numbers).collect()
    }

    /// The other way around, for a table whose rows are the series.
    fn turned(&self) -> Texts {
        let rows = (0..self.width()).map(|x| self.rows.iter().map(|row| row[x].clone()).collect());
        Texts {
            rows: rows.collect(),
            has_head: true,
        }
    }
}

/// What these texts are as numbers, read together. `None` when one of them is something else. An
/// empty one has none.
pub(super) fn numbers(texts: &[String]) -> Option<Vec<Option<f64>>> {
    let rows: Vec<Vec<String>> = texts.iter().map(|it| vec![it.clone()]).collect();
    let mut read = Numbers::read(&rows, &[0], None);
    let column = read.columns.pop()?;
    (read.unread == 0).then_some(column)
}

/// Numbers of some columns, read together because one tells how the others are written.
struct Numbers {
    /// Per column, one per row.
    columns: Vec<Vec<Option<f64>>>,
    unit: Option<String>,
    unread: usize,
}

impl Numbers {
    fn read(rows: &[Vec<String>], columns: &[usize], usual: Option<Decimal>) -> Numbers {
        let empty = String::new();
        let cell =
            |row: &'_ Vec<String>, at: usize| row.get(at).unwrap_or(&empty).trim().to_string();
        let mut unread = 0;
        let raw: Vec<Vec<Option<Raw>>> = columns
            .iter()
            .map(|at| {
                let cells = rows.iter().map(|row| {
                    let text = cell(row, *at);
                    let raw = Raw::read(&text);
                    // A dash is how people write that there is nothing.
                    let is_nothing = text.chars().all(|it| "-–—".contains(it));
                    unread += usize::from(raw.is_none() && !is_nothing);
                    raw
                });
                cells.collect()
            })
            .collect();
        let all = || raw.iter().flatten().flatten();
        let mut says = all().filter_map(Raw::says);
        let first = says.next();
        // Two ways in one table tell nothing.
        let is_one = says.all(|it| Some(it) == first);
        let decimal = first.filter(|_| is_one).or(usual);
        let mut units = all().map(|it| it.unit.clone());
        let unit = units.next().flatten();
        let unit = unit.filter(|it| units.all(|other| other.as_ref() == Some(it)));
        let columns = raw.iter().map(|column| {
            let values = column.iter().map(|raw| {
                let raw = raw.as_ref()?;
                let value = raw.value(decimal);
                unread += usize::from(value.is_none());
                // Between other numbers, the old macro counts 50% as a half.
                let is_part = usual.is_some() && raw.unit.as_deref() == Some("%");
                match is_part && unit.is_none() {
                    true => value.map(|it| it / 100.),
                    false => value,
                }
            });
            values.collect()
        });
        Numbers {
            columns: columns.collect(),
            unit,
            unread,
        }
    }
}

/// `var(--ds-chart-red-bold, #F15B50)`, `#F15B50` or `red`.
fn colour(text: &str) -> Option<[u8; 3]> {
    let text = text.trim();
    if let Some((_, rest)) = text.rsplit_once('#') {
        let digits: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
        let part = |at: usize| u8::from_str_radix(digits.get(at..at + 2)?, 16).ok();
        return match digits.len() {
            6 | 8 => Some([part(0)?, part(2)?, part(4)?]),
            3 => {
                let part =
                    |at: usize| Some(u8::from_str_radix(digits.get(at..=at)?, 16).ok()? * 17);
                Some([part(0)?, part(1)?, part(2)?])
            }
            _ => None,
        };
    }
    // The ones that people type. Any other gets a colour of ours.
    let named = [
        ("red", [255, 0, 0]),
        ("green", [0, 128, 0]),
        ("lime", [0, 255, 0]),
        ("blue", [0, 0, 255]),
        ("navy", [0, 0, 128]),
        ("yellow", [255, 255, 0]),
        ("orange", [255, 165, 0]),
        ("purple", [128, 0, 128]),
        ("magenta", [255, 0, 255]),
        ("pink", [255, 192, 203]),
        ("teal", [0, 128, 128]),
        ("cyan", [0, 255, 255]),
        ("gray", [128, 128, 128]),
        ("grey", [128, 128, 128]),
        ("black", [0, 0, 0]),
    ];
    let mut named = named.into_iter();
    named
        .find(|it| text.eq_ignore_ascii_case(it.0))
        .map(|it| it.1)
}

/// The rows of a table that has one of these ids. What draws a chart keeps the id in a mark on the
/// table, and not in the table.
fn table_with(ids: &[&str], node: &Value, depth: usize) -> Option<Value> {
    let is_one = |id: &Value| id.as_str().is_some_and(|id| ids.contains(&id));
    if adf::kind(node) == "table" {
        let marks = node["marks"].as_array().into_iter().flatten();
        let mut marks = marks.filter(|it| it["type"] == "fragment");
        if is_one(&node["attrs"]["localId"]) || marks.any(|it| is_one(&it["attrs"]["localId"])) {
            return Some(node.clone());
        }
    }
    // Deeper than this, no editor makes one.
    if depth > 40 {
        return None;
    }
    let below = adf::content(node).iter();
    below
        .into_iter()
        .find_map(|it| table_with(ids, it, depth + 1))
}

fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.into())
}

/// A number that can be written as a text too.
fn number(value: &Value) -> Option<f64> {
    let own = value
        .as_f64()
        .or_else(|| value.as_str()?.trim().parse().ok());
    own.filter(|it| it.is_finite())
}

const HEIGHTS: std::ops::RangeInclusive<f64> = 120. ..=900.;

fn height(chosen: Option<f64>, usual: f64) -> f32 {
    let chosen = chosen.filter(|it| *it > 0.).unwrap_or(usual);
    chosen.clamp(*HEIGHTS.start(), *HEIGHTS.end()) as f32
}

/// A chart of a table that is elsewhere on the page.
pub(super) fn of_table(it: &Macro, around: &Around) -> Result<Out, StoreError> {
    let Some(doc) = around.doc()? else {
        return Ok(Out::Problem("The text of this page isn't here yet.".into()));
    };
    let raw = &it.params.raw;
    let node = convert::node(it, doc);
    let marks = node.as_ref().and_then(|it| it["marks"].as_array());
    let consumer = marks.and_then(|all| all.iter().find(|it| it["type"] == "dataConsumer"));
    let sources = consumer.map_or(&raw["dataConsumerFallback"], |it| &it["attrs"]["sources"]);
    let ids: Vec<&str> = sources
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let gone = || Out::Problem("The table of this chart isn't on the page any more.".into());
    let Some(table) = table_with(&ids, doc, 0) else {
        return Ok(gone());
    };
    let blocks = adf::read(&serde_json::json!({"type": "doc", "content": [table]}));
    let Some(Block::Table { rows, .. }) = blocks.first() else {
        return Ok(gone());
    };
    Ok(Out::Chart(of_today(raw, &Texts::of(rows))))
}

fn of_today(raw: &Value, texts: &Texts) -> Chart {
    let setup = Setup::read(raw, texts);
    let (shape, x, mut ys) = (setup.shape, setup.names, setup.series);
    if shape == Shape::Pie {
        ys.truncate(1);
    }
    let is_used = |row: &&Vec<String>| {
        let mut cells = std::iter::once(&x).chain(&ys).filter_map(|at| row.get(*at));
        cells.any(|it| !it.is_empty())
    };
    let rows: Vec<Vec<String>> = texts.body().iter().filter(is_used).cloned().collect();
    let mut numbers = Numbers::read(&rows, &ys, None);
    let names = rows.iter().map(|row| row[x].clone());
    let places = match setup.adds_up {
        true => add_up(names, &mut numbers.columns),
        false => told_apart(names),
    };
    let series = ys.iter().zip(numbers.columns).zip(&setup.colours);
    let series = series.map(|((column, values), own)| Series {
        name: texts.head(*column),
        colour: own
            .as_deref()
            .filter(|_| shape != Shape::Pie)
            .and_then(colour),
        values,
    });
    let words = |text: String| Some(text.trim().to_string()).filter(|it| !it.is_empty());
    let chart = Chart {
        shape,
        title: words(setup.title),
        subtitle: None,
        x_label: words(setup.x_label).filter(|_| shape != Shape::Pie),
        y_label: words(setup.y_label).filter(|_| shape != Shape::Pie),
        places,
        what: texts.head(x),
        xs: Vec::new(),
        series: series.collect(),
        legend: setup.legend,
        is_stacked: false,
        is_sideways: setup.is_sideways,
        has_points: setup.has_points,
        is_smooth: setup.is_smooth,
        height: setup.height,
        unit: numbers.unit,
        unread: numbers.unread,
        more: false,
        shown: None,
    };
    cut(chart)
}

/// Draws no more than fits.
fn cut(mut chart: Chart) -> Chart {
    chart.more = chart.places.len() > MOST;
    chart.places.truncate(MOST);
    for series in &mut chart.series {
        series.values.truncate(MOST);
    }
    chart
}

/// Rows with the same name together. Those without any number stay without.
fn add_up(names: impl Iterator<Item = String>, columns: &mut [Vec<Option<f64>>]) -> Vec<String> {
    let mut places: Vec<String> = Vec::new();
    let mut known = std::collections::HashMap::new();
    let to: Vec<usize> = names
        .map(|name| {
            *known.entry(name.clone()).or_insert_with(|| {
                places.push(name);
                places.len() - 1
            })
        })
        .collect();
    for column in columns {
        let mut sums = vec![None; places.len()];
        for (value, at) in column.iter().zip(&to) {
            if let Some(value) = value {
                *sums[*at].get_or_insert(0.) += value;
            }
        }
        *column = sums;
    }
    places
}

/// "North" twice is "North" and "North (2)", as in Confluence.
fn told_apart(names: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::HashMap::new();
    let names = names.map(|name| {
        let count = seen.entry(name.clone()).or_insert(0);
        *count += 1;
        match *count {
            1 => name,
            count => format!("{name} ({count})"),
        }
    });
    names.collect()
}

/// The languages that write 1,5 for one and a half, of those that Confluence speaks.
const WITH_COMMA: &[&str] = &[
    "nl", "de", "fr", "es", "it", "pt", "da", "sv", "nb", "no", "fi", "pl", "cs", "ru", "tr", "hu",
    "ro", "sk", "uk", "vi", "id", "is", "et",
];

/// Whether nothing in here is a table, or can become one, that only Confluence sees.
fn has_no_table(blocks: &[Block]) -> bool {
    let is_plain = |text: &[Inline]| {
        text.iter().all(|it| match it {
            Inline::Macro(it) => it.anchor().is_some(),
            // An empty text is one too.
            Inline::Unknown { kind, .. } => kind == "text",
            _ => true,
        })
    };
    blocks.iter().all(|block| match block {
        Block::Paragraph { text, .. } | Block::Heading { text, .. } => is_plain(text),
        Block::Tasks(all) => all.iter().all(|it| is_plain(&it.text)),
        Block::Decisions(all) => all.iter().all(|it| is_plain(it)),
        Block::List { items, .. } => items.iter().all(|it| has_no_table(it)),
        Block::Quote(blocks) | Block::Panel { blocks, .. } | Block::Expand { blocks, .. } => {
            has_no_table(blocks)
        }
        Block::Layout { columns, .. } => columns.iter().all(|it| has_no_table(&it.blocks)),
        Block::Synced { blocks, .. } => blocks.as_deref().is_some_and(has_no_table),
        Block::Card { source, .. } => source.is_none(),
        Block::Macro(it) => it.anchor().is_some(),
        Block::Table { .. } | Block::Chart(_) | Block::Unknown { .. } => false,
        Block::Code { .. } | Block::Media(_) | Block::Rule => true,
    })
}

/// The old macro, whose tables are its text.
fn old(it: &Macro, params: &Params, _: &Around) -> Result<Out, StoreError> {
    let shape = match &*params.get("type").to_lowercase() {
        "pie" => Shape::Pie,
        "bar" => Shape::Bar,
        "line" => Shape::Line,
        "area" => Shape::Area,
        "scatter" => Shape::Scatter,
        _ => return Ok(Out::Ask),
    };
    let blocks = it.bodies.concat();
    let mut tables = blocks.iter().filter_map(|block| match block {
        Block::Table { rows, .. } => Some(rows),
        _ => None,
    });
    // A table that a macro makes, or that is deeper, is for Confluence.
    let is_simple = blocks.iter().all(|block| match block {
        Block::Table { rows, .. } => rows.iter().flatten().all(|it| has_no_table(&it.blocks)),
        block => has_no_table(std::slice::from_ref(block)),
    });
    if !is_simple {
        return Ok(Out::Ask);
    }
    let has_choice = ["tables", "columns"].map(|it| params.chosen(it).is_some());
    let Some(rows) = tables.next() else {
        return Ok(Out::Problem("This chart has no table in it.".into()));
    };
    // What it makes of several tables is Confluence's own.
    if has_choice.contains(&true) || tables.next().is_some() {
        return Ok(Out::Ask);
    }
    let by_column = params
        .get("dataOrientation")
        .eq_ignore_ascii_case("vertical");
    let own = Texts::of(rows);
    let texts = match by_column {
        true => own,
        false => own.turned(),
    };
    if texts.width() == 0 {
        return Ok(Out::Problem("The table of this chart is empty.".into()));
    }
    let mut ys: Vec<usize> = (1..texts.width()).collect();
    if shape == Shape::Pie {
        // Measured: of columns it takes the first, and of rows the last.
        ys = match by_column {
            true => ys.into_iter().take(1).collect(),
            false => ys.into_iter().next_back().into_iter().collect(),
        };
    }
    let language = params.chosen("language").unwrap_or("en").to_lowercase();
    let usual = match WITH_COMMA.contains(&&*language) {
        true => Decimal::Comma,
        false => Decimal::Point,
    };
    let body = texts.body();
    let mut numbers = Numbers::read(body, &ys, Some(usual));
    let mut places: Vec<String> = body.iter().map(|row| row[0].clone()).collect();
    let mut xs = Vec::new();
    if shape == Shape::Scatter {
        let across = Numbers::read(body, &[0], Some(usual));
        numbers.unread += across.unread;
        let across = across.columns.into_iter().next().unwrap_or_default();
        let has_x = |at: usize| across.get(at).is_some_and(Option::is_some);
        let keep = |at: &mut usize| {
            *at += 1;
            has_x(*at - 1)
        };
        let mut at = 0;
        places.retain(|_| keep(&mut at));
        for column in &mut numbers.columns {
            let mut at = 0;
            column.retain(|_| keep(&mut at));
        }
        xs = across.into_iter().flatten().take(MOST).collect();
    }
    let colours = params.chosen("colors").unwrap_or_default();
    let colours: Vec<_> = colours.split(',').map(colour).collect();
    let series = ys.iter().zip(numbers.columns).enumerate();
    let series = series.map(|(at, (column, values))| Series {
        name: texts.head(*column),
        colour: colours
            .get(at)
            .copied()
            .flatten()
            .filter(|_| shape != Shape::Pie),
        values,
    });
    let side = match &*params.get("dataDisplay").to_lowercase() {
        "before" => Some(Side::Above),
        "after" | "true" => Some(Side::Below),
        _ => None,
    };
    let chosen = |name: &str| params.chosen(name).map(String::from);
    let own_height = params.chosen("height").and_then(|it| it.parse().ok());
    Ok(Out::Chart(cut(Chart {
        shape,
        title: chosen("title"),
        subtitle: chosen("subTitle"),
        x_label: chosen("xLabel").filter(|_| shape != Shape::Pie),
        y_label: chosen("yLabel").filter(|_| shape != Shape::Pie),
        places,
        what: match texts.has_head {
            true => texts.rows[0][0].clone(),
            false => String::new(),
        },
        xs,
        series: series.collect(),
        legend: params.is_on("legend").then_some(LegendAt::Bottom),
        is_stacked: params.is_on("stacked") && matches!(shape, Shape::Bar | Shape::Area),
        is_sideways: params.get("orientation").eq_ignore_ascii_case("horizontal"),
        has_points: params.is_on("showShapes"),
        is_smooth: false,
        height: height(own_height, 300.),
        unit: numbers.unit,
        unread: numbers.unread,
        more: false,
        shown: side.map(|side| (side, blocks.clone())),
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(cells: &[&str], usual: Option<Decimal>) -> Vec<Option<f64>> {
        let rows: Vec<_> = cells.iter().map(|it| vec![it.to_string()]).collect();
        Numbers::read(&rows, &[0], usual).columns.remove(0)
    }

    #[test]
    fn numbers_in_two_languages() {
        // Alone, three digits behind a sign are thousands.
        for (text, value) in [
            ("12", 12.),
            ("1.300", 1300.),
            ("1,300", 1300.),
            ("0.125", 0.125),
            ("0,125", 0.125),
            ("1,5", 1.5),
            ("1.234.567,89", 1_234_567.89),
            ("1,234,567.89", 1_234_567.89),
            ("12,34,567", 1_234_567.),
            ("1 300,5", 1300.5),
            ("1\u{202f}300", 1300.),
            ("1’300", 1300.),
            ("€ 1.300,50", 1300.5),
            ("-$5", -5.),
            ("$-5", -5.),
            ("(5)", -5.),
            ("−5", -5.),
            ("45%", 45.),
            ("45 %", 45.),
            ("10 EUR", 10.),
            ("EUR 10", 10.),
            (".5", 0.5),
        ] {
            assert_eq!(values(&[text], None), [Some(value)], "{text}");
        }
        for text in [
            "",
            "-",
            "10 apples",
            "3 4",
            "1.2.3",
            "2026-12-27",
            "1:30",
            "--5",
            "%",
            ".",
            "€€5",
            "1,2345,678",
            "é12",
        ] {
            assert_eq!(values(&[text], None), [None], "{text}");
        }
        // Another number tells what the open one is.
        assert_eq!(values(&["1.300", "2,5"], None), [Some(1300.), Some(2.5)]);
        assert_eq!(values(&["1.300", "2.5"], None), [Some(1.3), Some(2.5)]);
        assert_eq!(values(&["1,300", "2.5"], None), [Some(1300.), Some(2.5)]);
        assert_eq!(values(&["2.900"], Some(Decimal::Point)), [Some(2.9)]);
        let mixed = ["1.300", "2,5"];
        assert_eq!(
            values(&mixed, Some(Decimal::Point)),
            [Some(1300.), Some(2.5)]
        );
        // The old macro counts a percent as a part, unless all of them are.
        assert_eq!(
            values(&["50%", "2"], Some(Decimal::Point)),
            [Some(0.5), Some(2.)]
        );
        assert_eq!(values(&["50%"], Some(Decimal::Point)), [Some(50.)]);
    }

    #[test]
    fn units() {
        let unit = |cells: &[&str]| {
            let rows: Vec<_> = cells.iter().map(|it| vec![it.to_string()]).collect();
            let read = Numbers::read(&rows, &[0], None);
            (read.unit, read.unread)
        };
        assert_eq!(unit(&["5%", "", "6 %"]), (Some("%".into()), 0));
        assert_eq!(unit(&["5%", "6"]), (None, 0));
        assert_eq!(unit(&["€5", "$6", "soon"]), (None, 1));
        assert_eq!(written(-1204.5, Some("€")), "-€1,204.5");
        assert_eq!(written(1_000_000., None), "1,000,000");
        assert_eq!(written(0.05, Some("%")), "0.05%");
        assert_eq!(written(-0.001, Some("EUR")), "EUR 0");
    }

    #[test]
    fn colours() {
        assert_eq!(
            colour("var(--ds-chart-red-bold, #F15B50)"),
            Some([0xf1, 0x5b, 0x50])
        );
        assert_eq!(colour("#0f0"), Some([0, 255, 0]));
        assert_eq!(colour(" Teal "), Some([0, 128, 128]));
        for text in ["", "#é12", "#12", "rebeccapurple"] {
            assert_eq!(colour(text), None, "{text}");
        }
    }
}
