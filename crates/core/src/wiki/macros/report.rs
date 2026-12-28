//! The report about the content properties of other pages.

use std::collections::{BTreeMap, btree_map::Entry};

use chrono::NaiveDate;
use serde_json::Value;

use super::{
    About, Around, Cell, File, Group, Key, Out, Param, ParamKind as Is, Params, Table, TableRow,
    chart::numbers,
    lists::{COPYING, On, Order, sort},
    out::{compare, paragraph, words},
    param,
    reuse::{Taken, bodies, take},
};
use crate::{
    adf::{self, Block, Inline, Macro},
    search::fold,
    store::StoreError,
    wiki::{Kind, find::Filters},
};

pub(super) const FILE: File = File {
    about: &[About {
        key: "detailssummary",
        name: "Content properties report",
        group: Group::Content,
        params: &[
            param("cql", "Filters", Is::Cql).required(),
            param("id", "Name of the properties", Is::Text),
            param("firstcolumn", "Heading of the title column", Is::Text).or("Title"),
            param("headings", "Columns to show", Is::Text),
            param("pageSize", "Rows on a page", Is::Number { most: Some(30) }).or("30"),
            param("sortBy", "Sort by", Is::Text).or("Modified"),
            param("reverseSort", "Reverse order", Is::Switch).or("false"),
            COMMENTS,
            param("showLikesCount", "Show number of likes", Is::Switch).or("false"),
            param("showPageLabels", "Show labels", Is::Switch).or("false"),
        ],
        can_insert: true,
    }],
    work_out,
};

const COMMENTS: Param =
    param("showCommentsCount", "Show number of comments", Is::Switch).or("false");

/// The texts of more pages than this take too long.
const PAGES: usize = 1000;
/// So many blocks fit in all cells together.
const BLOCKS: usize = 20_000;

const CUT_CELLS: &str = "This is too much for one report, so the last pages have empty cells.";
const FEW: &str = "Only the first 1,000 pages are in this report.";

/// Heads and what is next to them, or below them, in the first table.
fn properties(node: &Value) -> Vec<(String, &[Value])> {
    let Some(table) = table(node) else {
        return Vec::new();
    };
    let rows: Vec<&[Value]> = adf::content(table).iter().map(adf::content).collect();
    let is_head = |cell: &Value| adf::kind(cell) == "tableHeader";
    let has_side = rows.iter().all(|row| row.first().is_some_and(is_head));
    let is_top = |row: &[Value]| !row.is_empty() && row.iter().all(is_head);
    let has_top = rows.first().is_some_and(|row| is_top(row));
    let pairs: Vec<(&Value, &Value)> = match (&rows[..], has_top && !has_side) {
        ([heads, values, ..], true) => heads.iter().zip(*values).collect(),
        (_, true) => Vec::new(),
        // With heads on both sides, the row at the top is about the two columns.
        (rows, false) => {
            let rows = rows.iter().filter(|row| rows.len() == 1 || !is_top(row));
            rows.filter_map(|row| Some((row.first()?, row.get(1)?)))
                .collect()
        }
    };
    let named = pairs.into_iter().map(|(head, value)| {
        let head = adf::plain(head);
        (head, adf::content(value))
    });
    named.filter(|(head, _)| !head.is_empty()).collect()
}

fn table(node: &Value) -> Option<&Value> {
    match adf::kind(node) == "table" {
        true => Some(node),
        false => adf::content(node).iter().find_map(table),
    }
}

/// `Owner, "Red, or blue"`.
fn headings(text: &str) -> Vec<String> {
    let (mut all, mut one, mut is_quoted) = (Vec::new(), String::new(), false);
    let mut letters = text.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            // Two of them in quotes are one.
            '"' if is_quoted && letters.peek() == Some(&'"') => {
                letters.next();
                one.push('"');
            }
            '"' => is_quoted = !is_quoted,
            ',' if !is_quoted => all.push(std::mem::take(&mut one)),
            letter => one.push(letter),
        }
    }
    all.push(one);
    let all = all.into_iter().map(|it| it.trim().to_string());
    all.filter(|it| !it.is_empty()).collect()
}

fn day(blocks: &[Block], words: &str) -> Option<NaiveDate> {
    if let [Block::Paragraph { text, .. }] = blocks {
        let is_space =
            |it: &&Inline| matches!(it, Inline::Text { text, .. } if text.trim().is_empty());
        let mut all = text.iter().filter(|it| !is_space(it));
        if let (Some(Inline::Date(day)), None) = (all.next(), all.next()) {
            return Some(*day);
        }
    }
    NaiveDate::parse_from_str(words, "%Y-%m-%d").ok()
}

/// One column sorts in one way: by number or by day when all that is in it is one.
fn cells(column: Vec<Vec<Block>>) -> Vec<Cell> {
    let texts: Vec<String> = column.iter().map(|it| words(it)).collect();
    let filled = || column.iter().zip(&texts).filter(|it| !it.1.is_empty());
    let has_any = filled().next().is_some();
    let days = has_any && filled().all(|(blocks, words)| day(blocks, words).is_some());
    let numbers = numbers(&texts).filter(|_| has_any && !days);
    let keys: Vec<Key> = texts
        .iter()
        .enumerate()
        .map(|(at, words)| match (&numbers, days) {
            _ if words.is_empty() => Key::Nothing,
            (_, true) => day(&column[at], words).map_or(Key::Nothing, Key::Day),
            (Some(all), _) => all[at].map_or(Key::Nothing, Key::Number),
            _ => Key::Words(fold(words)),
        })
        .collect();
    let all = column.into_iter().zip(keys);
    all.map(|(blocks, key)| Cell::Value { blocks, key })
        .collect()
}

fn work_out(_: &Macro, params: &Params, around: &Around) -> Result<Out, StoreError> {
    // A report in a cell of a report would read all pages again for each row.
    if around.taken.iter().any(|it| matches!(it, Taken::Cell(_))) {
        return Ok(Out::Ask);
    }
    let on = On::new(params, around)?;
    let chosen = ["cql", "label", "labels"];
    if chosen.iter().all(|it| params.chosen(it).is_none()) {
        return Ok(Out::Problem("Choose a label for this report.".into()));
    }
    let mut found = match on.found()? {
        Ok(found) => found,
        Err(out) => return Ok(out),
    };
    let (by, reverse) = (params.get("sortBy"), params.is_on("reverseSort"));
    let title = params.get("firstcolumn");
    let is_by = |name: &str| by.eq_ignore_ascii_case(name);
    let order = match () {
        _ if is_by("title") || is_by(title) => Some(Order::Title),
        _ if is_by("created") => Some(Order::Created),
        _ if is_by("modified") => Some(Order::Changed),
        _ => None,
    };
    // The last changed first, also as the order in which equal rows stay.
    let is_down = match order {
        Some(Order::Title | Order::Created) => reverse,
        Some(_) => !reverse,
        None => true,
    };
    sort(&mut found.all, order.unwrap_or(Order::Changed), is_down);

    let id = params.chosen("id");
    around.left.set(match around.taken.len() {
        1 => BLOCKS,
        _ => around.left.get(),
    });
    let is_few = found.all.len() > PAGES;
    found.all.truncate(PAGES);
    let mut has_all_texts = true;
    // The first way that someone wrote a head, by how it is found.
    let mut heads: BTreeMap<String, String> = BTreeMap::new();
    let mut rows = Vec::new();
    for content in found.all {
        let Some(text) = around.store.text(content.id)? else {
            // Nobody writes properties on a whiteboard.
            has_all_texts &= !matches!(content.kind, Kind::Page | Kind::Blog);
            continue;
        };
        let address = on.address(content);
        let mut all = Vec::new();
        bodies("details", &text.doc, &mut all);
        for node in all {
            let own = Macro::of(&node["attrs"]);
            let own = own.params.get("id").or_else(|| own.params.get("label"));
            if id.is_some_and(|id| own.map(str::trim) != Some(id)) {
                continue;
            }
            let mut values = BTreeMap::new();
            for (head, nodes) in properties(node) {
                let key = fold(&head);
                heads.entry(key.clone()).or_insert(head);
                // The first of two with the same name counts.
                if let Entry::Vacant(place) = values.entry(key) {
                    let what = Taken::Cell(content.id);
                    place.insert(take(content, &address, nodes, what, around)?);
                }
            }
            rows.push((content, address.clone(), values));
        }
    }

    // Also by a column that doesn't show.
    let by = fold(by);
    let is_by_property = order.is_none() && heads.contains_key(&by);
    if is_by_property {
        let values = rows.iter().map(|it| it.2.get(&by).cloned());
        let keys = cells(values.map(Option::unwrap_or_default).collect());
        let mut all: Vec<_> = keys.into_iter().zip(rows).collect();
        all.sort_by(|one, other| compare(&one.0, &other.0, reverse));
        rows = all.into_iter().map(|it| it.1).collect();
    }
    let chosen = params.chosen("headings").map(headings);
    let shown: Vec<(String, String)> = match chosen {
        Some(chosen) => chosen.into_iter().map(|it| (fold(&it), it)).collect(),
        None => heads.into_iter().collect(),
    };
    let mut table: Vec<TableRow> = rows
        .iter()
        .map(|(content, address, _)| TableRow {
            id: content.id,
            address: address.clone(),
            cells: vec![Cell::Title(content.title.clone())],
        })
        .collect();
    let mut columns = vec![title.to_string()];
    for (key, name) in shown {
        let column = rows
            .iter()
            .map(|it| it.2.get(&key).cloned().unwrap_or_default());
        let column = cells(column.collect());
        for (row, cell) in table.iter_mut().zip(column) {
            row.cells.push(cell);
        }
        columns.push(name);
    }
    let comments = params.is_on(COMMENTS.name);
    let (likes, labels) = (
        params.is_on("showLikesCount"),
        params.is_on("showPageLabels"),
    );
    let mut has_extras = true;
    for (row, (content, ..)) in table.iter_mut().zip(&rows) {
        if comments {
            let count = around.store.comments(content.id)?.len();
            row.cells.push(Cell::Number(count as u64));
        }
        let extras = content.extras.as_ref();
        has_extras &= extras.is_some() || !(likes || labels);
        if likes {
            row.cells.push(match extras {
                Some(it) => Cell::Number(it.likes),
                None => Cell::Text(Vec::new()),
            });
        }
        if labels {
            let names = extras.map(|it| it.labels.join(", ")).unwrap_or_default();
            let names = (!names.is_empty()).then(|| paragraph(&names));
            row.cells.push(Cell::Text(names.into_iter().collect()));
        }
    }
    let is_cut = around.left.get() == 0;
    let more = [(comments, "Comments"), (likes, "Likes"), (labels, "Labels")];
    columns.extend(more.iter().filter(|it| it.0).map(|it| it.1.to_string()));
    let counted = columns.len() - more.iter().filter(|it| it.0).count();
    // A property with the name of a count wins from that count.
    if order.is_none()
        && !is_by_property
        && let Some(at) = columns.iter().skip(counted).position(|it| fold(it) == by)
    {
        let at = at + counted;
        table.sort_by(|one, other| compare(&one.cells[at], &other.cells[at], reverse));
    }
    let is_whole = on.is_whole()
        && has_all_texts
        && has_extras
        && (!comments || around.store.comments_complete()?);
    Ok(Out::Table(Table {
        name: match found.name.is_empty() {
            true => "Content properties".into(),
            false => format!("Content properties of pages with the label {}", found.name),
        },
        columns,
        rows: table,
        page: params.number("pageSize").unwrap_or(30).min(30),
        more: false,
        search: Filters::default(),
        gaps: match (is_whole, is_few) {
            (false, _) => Some(COPYING),
            (true, true) => Some(FEW),
            _ => is_cut.then_some(CUT_CELLS),
        },
        empty: "No page here has content properties that fit this report.",
    }))
}
