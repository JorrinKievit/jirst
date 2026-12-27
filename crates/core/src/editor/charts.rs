//! Charts of a table in the document: making one, its settings, and staying with its table.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use super::{
    Editor, Refused, TableAct,
    tree::{Holder, HolderNode, Node, TextKind, Whole, WholeNode, local_id},
};
use crate::wiki::macros::{
    Chart, Setup,
    chart::{CellText, OfTable, follow},
};

/// The ids by which a chart can find a table. The first is the one that Confluence uses.
fn ids_of(table: &HolderNode) -> impl Iterator<Item = &str> {
    let marks = table.marks().iter().filter(|it| it["type"] == "fragment");
    let marks = marks.map(|it| &it["attrs"]["localId"]);
    let ids = marks.chain([table.attr("localId")]);
    ids.filter_map(Value::as_str)
}

/// The ids of the table that a chart draws.
fn sources(chart: &WholeNode) -> Vec<&str> {
    let marks = chart.raw["marks"].as_array().into_iter().flatten();
    let mark = marks.into_iter().find(|it| it["type"] == "dataConsumer");
    let own = match mark {
        Some(mark) => &mark["attrs"]["sources"],
        None => &chart.raw["attrs"]["parameters"]["dataConsumerFallback"],
    };
    let own = own.as_array().into_iter().flatten();
    own.filter_map(Value::as_str).collect()
}

/// The words of a cell. A chart is drawn again at each letter in its table, so plain text is read
/// from where it is, and only a cell with something else in it goes through its JSON.
fn cell_text(cell: &Node) -> Option<CellText> {
    let Node::Holder(it) = cell else {
        return None;
    };
    let Holder::Cell {
        header,
        columns,
        rows,
    } = it.kind
    else {
        return None;
    };
    let is_plain = |node: &Node| {
        matches!(node, Node::Text(it) if it.line.atoms.is_empty()
            && matches!(it.kind, TextKind::Paragraph | TextKind::Heading(_)))
    };
    let text = if it.children.iter().all(is_plain) {
        let lines = it.children.iter().filter_map(|node| match node {
            Node::Text(it) => Some(&*it.line.text),
            _ => None,
        });
        let words = lines.flat_map(str::split_whitespace);
        words.collect::<Vec<_>>().join(" ")
    } else {
        CellText::words(&it.children.iter().map(Node::json).collect())
    };
    Some(CellText {
        text,
        header,
        columns,
        rows,
    })
}

/// Every table and chart, also a chart in a cell.
fn each<'a>(nodes: &'a [Node], f: &mut dyn FnMut(&'a Node)) {
    for node in nodes {
        match node {
            Node::Holder(it) => {
                if it.kind == Holder::Table {
                    f(node);
                }
                each(&it.children, f);
            }
            Node::Whole(it) if it.kind() == Whole::Chart => f(node),
            _ => {}
        }
    }
}

/// Changes every chart that `f` has another version of.
fn change_charts(nodes: &mut [Node], f: &mut dyn FnMut(&WholeNode) -> Option<Value>) {
    for node in nodes {
        match node {
            Node::Holder(it) => {
                let mut found = false;
                each(&it.children, &mut |it| {
                    found |= matches!(it, Node::Whole(_))
                });
                if found {
                    let it = std::sync::Arc::make_mut(it);
                    change_charts(&mut it.children, f);
                }
            }
            Node::Whole(it) if it.kind() == Whole::Chart => {
                if let Some(raw) = f(it) {
                    let mut new = WholeNode::clone(it);
                    new.raw = raw;
                    *node = Node::Whole(new.into());
                }
            }
            _ => {}
        }
    }
}

impl Editor {
    fn chart(&self, key: u64) -> Option<&WholeNode> {
        match self.node(&self.path(key)?)? {
            Node::Whole(it) if it.kind() == Whole::Chart => Some(it),
            _ => None,
        }
    }

    /// The table that a chart draws. It is the same `Node` until something in it changes.
    pub fn table_of_chart(&self, key: u64) -> Option<&Node> {
        let ids = sources(self.chart(key)?);
        let mut found = None;
        each(&self.nodes, &mut |node| {
            if let Node::Holder(it) = node
                && found.is_none()
                && ids_of(it).any(|id| ids.contains(&id))
            {
                found = Some(node);
            }
        });
        found
    }

    /// The charts that draw a table.
    pub fn charts_of(&self, table: u64) -> Vec<u64> {
        let node = self.path(table).and_then(|path| self.holder_at(&path));
        let ids: Vec<&str> = node.map_or(Vec::new(), |it| ids_of(it).collect());
        let mut all = Vec::new();
        each(&self.nodes, &mut |node| {
            if let Node::Whole(it) = node
                && sources(it).iter().any(|id| ids.contains(id))
            {
                all.push(it.key);
            }
        });
        all
    }

    /// The charts elsewhere that draw a table in one of these blocks.
    pub fn charts_left_by(&self, blocks: &[u64]) -> Vec<u64> {
        let blocks = blocks.iter().filter_map(|key| self.node(&self.path(*key)?));
        let (mut tables, mut inside) = (Vec::new(), Vec::new());
        for block in blocks {
            each(std::slice::from_ref(block), &mut |node| match node {
                Node::Holder(it) => tables.push(it.key),
                node => inside.push(node.key()),
            });
        }
        let charts = tables.into_iter().flat_map(|table| self.charts_of(table));
        let mut left: Vec<_> = charts.filter(|chart| !inside.contains(chart)).collect();
        left.sort();
        left.dedup();
        left
    }

    /// The charts of the page.
    pub fn charts(&self) -> Vec<u64> {
        let mut all = Vec::new();
        each(&self.nodes, &mut |node| {
            if let Node::Whole(it) = node {
                all.push(it.key);
            }
        });
        all
    }

    fn of_table(&self, key: u64) -> Option<OfTable> {
        let rows = self.table_of_chart(key)?.children().iter();
        let rows = rows.map(|row| row.children().iter().filter_map(cell_text).collect());
        Some(OfTable::of_cells(&rows.collect::<Vec<_>>()))
    }

    /// A chart as it is drawn now, its settings, and what the columns of its table are called.
    /// `None` when its table is gone.
    pub fn read_chart(&self, key: u64) -> Option<(Chart, Setup, Vec<String>)> {
        let table = self.of_table(key)?;
        let raw = &self.chart(key)?.raw["attrs"]["parameters"];
        Some((table.chart(raw), table.setup(raw), table.heads()))
    }

    /// Makes a chart below the table that the selection is in, and gives its key.
    pub fn make_chart(&mut self) -> Result<u64, Refused> {
        self.once(|it| {
            let path = it.table().ok_or(Refused::Nothing)?.path;
            let table = it.holder_mut(&path).ok_or(Refused::Nothing)?;
            let marks = table.marks().iter().filter(|it| it["type"] == "fragment");
            let mut ids = marks.filter_map(|it| it["attrs"]["localId"].as_str());
            let id = match ids.next().map(String::from) {
                Some(id) => id,
                None => {
                    let id = local_id();
                    table.set_mark("fragment", Some(json!({"localId": id})));
                    id.as_str().unwrap_or_default().into()
                }
            };
            let table = it.node(&path).map(Node::json).unwrap_or_default();
            let mut parameters = OfTable::new(&table).ok_or(Refused::Nothing)?.new_chart();
            parameters["extensionTitle"] = "Chart".into();
            parameters["dataConsumerFallback"] = json!([id]);
            let chart = Node::whole(json!({
                "type": "extension",
                "attrs": {
                    "extensionType": "com.atlassian.chart",
                    "extensionKey": "chart:default",
                    "layout": "default",
                    "localId": local_id(),
                    "parameters": parameters,
                },
                "marks": [{"type": "dataConsumer", "attrs": {"sources": [id]}}],
            }));
            let key = chart.key();
            let (at, parent) = path.split_last().ok_or(Refused::Nothing)?;
            let children = it.children_mut(parent).ok_or(Refused::Nothing)?;
            children.insert(at + 1, chart);
            if children.len() == at + 2 {
                // Somewhere to go on.
                children.push(Node::blank());
            }
            Ok(key)
        })
    }

    /// Gives a chart other settings. `goes_on` makes one step back of this and the last change, such
    /// as for the next letter of a title.
    pub fn set_chart(&mut self, key: u64, to: &Setup, goes_on: bool) -> Result<(), Refused> {
        let table = self.of_table(key).ok_or(Refused::Nothing)?;
        self.once_with(goes_on, |it| {
            let path = it.path(key).ok_or(Refused::Nothing)?;
            it.change_whole(&path, |raw| {
                table.change(&mut raw["attrs"]["parameters"], to);
            });
            Ok(())
        })
    }

    /// Does what leaves nothing of the table that the selection is in, and its charts go too.
    pub fn remove_table_and_charts(&mut self, act: TableAct) -> Result<(), Refused> {
        self.once(|it| {
            let path = it.table().ok_or(Refused::Nothing)?.path;
            let table = it.node(&path).map(Node::key).ok_or(Refused::Nothing)?;
            let charts = it.charts_of(table);
            it.change_table(act)?;
            it.take_charts(&charts);
            Ok(())
        })
    }

    pub(super) fn take_charts(&mut self, charts: &[u64]) {
        for chart in charts {
            let Some(path) = self.path(*chart) else {
                continue;
            };
            self.take(&path);
            // What it was in, such as a column, stays.
            let children = self.children_mut(&path[..path.len() - 1]);
            if let Some(children) = children.filter(|it| it.is_empty()) {
                children.push(Node::blank());
            }
        }
    }

    /// Columns of a table got another place, or went away.
    pub(super) fn charts_follow(&mut self, table: &[usize], to: &dyn Fn(usize) -> Option<usize>) {
        let Some(table) = self.holder_at(table) else {
            return;
        };
        let ids: Vec<String> = ids_of(table).map(String::from).collect();
        change_charts(&mut self.nodes, &mut |chart| {
            let is_of = sources(chart)
                .iter()
                .any(|id| ids.iter().any(|it| it == id));
            is_of.then(|| {
                let mut raw = chart.raw.clone();
                follow(&mut raw["attrs"]["parameters"], to);
                raw
            })
        });
    }

    /// Copies for this document. A table that is here already gets an id of its own, and the
    /// charts that came along with it draw the copy.
    pub(super) fn renew_links(&self, nodes: Vec<Node>) -> Vec<Node> {
        renew(nodes, &mut self.table_ids())
    }

    /// The ids of the tables that are here.
    pub(super) fn table_ids(&self) -> HashSet<String> {
        let mut here = HashSet::new();
        each(&self.nodes, &mut |node| {
            if let Node::Holder(it) = node {
                here.extend(ids_of(it).map(String::from));
            }
        });
        here
    }
}

/// As `renew_links`, for a document with these tables.
pub(super) fn renew(mut nodes: Vec<Node>, here: &mut HashSet<String>) -> Vec<Node> {
    let mut new: HashMap<String, Value> = HashMap::new();
    renew_tables(&mut nodes, here, &mut new);
    if !new.is_empty() {
        change_charts(&mut nodes, &mut |chart| {
            let mut raw = chart.raw.clone();
            let renew = |ids: Option<&mut Value>| {
                for id in ids.and_then(Value::as_array_mut).into_iter().flatten() {
                    if let Some(new) = id.as_str().and_then(|id| new.get(id)) {
                        *id = new.clone();
                    }
                }
            };
            let marks = raw.get_mut("marks").and_then(Value::as_array_mut);
            for mark in marks.into_iter().flatten() {
                if mark["type"] == "dataConsumer" {
                    renew(mark.pointer_mut("/attrs/sources"));
                }
            }
            renew(raw.pointer_mut("/attrs/parameters/dataConsumerFallback"));
            Some(raw)
        });
    }
    nodes
}

fn renew_tables(nodes: &mut [Node], here: &mut HashSet<String>, new: &mut HashMap<String, Value>) {
    for node in nodes {
        let Node::Holder(it) = node else {
            continue;
        };
        // Also one in a macro in a cell.
        let mut has_table = false;
        each(&it.children, &mut |it| {
            has_table |= matches!(it, Node::Holder(_))
        });
        if has_table {
            renew_tables(&mut std::sync::Arc::make_mut(it).children, here, new);
        }
        if it.kind != Holder::Table {
            continue;
        }
        let mark = it.marks().iter().find(|it| it["type"] == "fragment");
        let Some(id) = mark
            .and_then(|it| it["attrs"]["localId"].as_str())
            .map(String::from)
        else {
            continue;
        };
        if !here.insert(id.clone()) {
            let own = local_id();
            let it = std::sync::Arc::make_mut(it);
            it.set_mark("fragment", Some(json!({"localId": own})));
            new.insert(id, own);
        }
    }
}
