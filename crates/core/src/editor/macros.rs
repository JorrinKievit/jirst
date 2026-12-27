//! Macros. Only what is in them is text: their settings stay as they are until someone changes them.

use serde_json::{Value, json};

use super::{
    Editor, Refused, Spot,
    act::{fit_whole, fits_in},
    blocks::check_depth,
    tree::{Holder, HolderNode, Node, Place, WholeNode, has_macro},
};
use crate::adf;

impl Editor {
    /// Which macro is here: its block, or its place in a text.
    pub fn macro_at(&self, at: Spot) -> Option<adf::Macro> {
        match self.node(&self.path(at.text)?)? {
            Node::Text(text) => match &text.line.atom_at(at.at)?.inline {
                adf::Inline::Macro(it) => Some(it.clone()),
                _ => None,
            },
            Node::Holder(holder) if matches!(holder.kind, Holder::Macro(_)) => {
                Some(adf::Macro::of(holder.attrs()))
            }
            Node::Whole(whole) if whole.is_macro() => Some(adf::Macro::of(&whole.raw["attrs"])),
            _ => None,
        }
    }

    /// The keys of all macros that are a block, from top to bottom.
    pub fn macros(&self) -> Vec<u64> {
        fn add(nodes: &[Node], out: &mut Vec<u64>) {
            for node in nodes {
                let is_macro = match node {
                    Node::Holder(it) => matches!(it.kind, Holder::Macro(_)),
                    Node::Whole(it) => it.is_macro(),
                    Node::Text(_) => false,
                };
                out.extend(is_macro.then(|| node.key()));
                add(node.children(), out);
            }
        }
        let mut out = Vec::new();
        add(&self.nodes, &mut out);
        out
    }

    /// Puts a macro with a body around the selected blocks. `attrs` says which one, as in the
    /// document.
    pub fn wrap_in_macro(&mut self, attrs: Value) -> Result<(), Refused> {
        self.once(|it| {
            let (mut parent, mut range) = it.blocks().ok_or(Refused::Nothing)?;
            let place = loop {
                let place = it.place(&parent);
                if let Some(place) = place.filter(|place| place.takes("bodiedExtension")) {
                    break place;
                }
                if place.is_some_and(Place::is_closed) {
                    return Err(Refused::NotAllowed);
                }
                let last = parent.pop().ok_or(Refused::NotAllowed)?;
                range = last..last + 1;
            };
            let nodes = it.children(&parent)[range.clone()].to_vec();
            let fits = |node: &Node| fits_in(node, Place::Macro) && !has_macro(node);
            if !nodes.iter().all(fits) {
                return Err(Refused::NotAllowed);
            }
            let wrapped = Node::Holder(HolderNode::of_macro(attrs, nodes).into());
            let wrapped = fit_whole(wrapped, place).ok_or(Refused::NotAllowed)?;
            check_depth(parent.len(), &wrapped)?;
            if let Some(children) = it.children_mut(&parent) {
                children.splice(range, [wrapped]);
            }
            Ok(())
        })
    }

    /// Gives a macro other settings: all of its `parameters`, as in the document. `at` is its
    /// block, or its place in a text.
    ///
    /// `goes_on`: someone is still at it, so it is one step of undo with the change before it.
    pub fn set_macro(&mut self, at: Spot, parameters: Value, goes_on: bool) -> Result<(), Refused> {
        self.once_with(goes_on, |it| {
            let path = it.path(at.text).ok_or(Refused::Nothing)?;
            match it.node(&path) {
                Some(Node::Text(text)) => {
                    let new =
                        json!({"type": "inlineExtension", "attrs": {"parameters": parameters}});
                    let atom = text.line.atom_at(at.at);
                    let is_macro =
                        |atom: &super::Atom| matches!(atom.inline, adf::Inline::Macro(_));
                    if !atom.is_some_and(is_macro) {
                        return Err(Refused::Nothing);
                    }
                    if let Some(text) = it.text_mut(&path) {
                        text.line.change_atom(at.at, &new);
                    }
                }
                Some(Node::Holder(holder)) if matches!(holder.kind, Holder::Macro(_)) => {
                    if let Some(holder) = it.holder_mut(&path) {
                        holder.set_attr("parameters", parameters);
                    }
                }
                Some(Node::Whole(whole)) if whole.is_macro() => {
                    it.change_whole(&path, |raw| raw["attrs"]["parameters"] = parameters);
                }
                _ => return Err(Refused::Nothing),
            }
            Ok(())
        })
    }

    /// Takes the blocks out of a macro, layout, panel, expand or quote, which goes away.
    pub fn unwrap(&mut self, key: u64) -> Result<(), Refused> {
        self.once(|it| {
            let path = it.path(key).ok_or(Refused::Nothing)?;
            match it.node(&path).and_then(Node::kind) {
                Some(Holder::Layout) => return it.open_layout(&path),
                Some(
                    Holder::Macro(_) | Holder::Panel(_) | Holder::Expand { .. } | Holder::Quote,
                ) => it.unwrap_at(&path),
                _ => return Err(Refused::Nothing),
            }
            // It stays when something in it can't be outside.
            match it.path(key) {
                Some(_) => Err(Refused::NotAllowed),
                None => Ok(()),
            }
        })
    }

    /// Whether what is at a path, or something around it, is a macro.
    pub(super) fn is_in_macro(&self, path: &[usize]) -> bool {
        let mut around = (1..=path.len()).map(|depth| &path[..depth]);
        around.any(|path| self.place(path) == Some(Place::Macro))
    }

    pub(super) fn change_whole(&mut self, path: &[usize], change: impl FnOnce(&mut Value)) {
        if let Some(node) = super::tree::node_at_mut(&mut self.nodes, path)
            && let Node::Whole(whole) = node
        {
            let mut new = WholeNode::clone(whole);
            change(&mut new.raw);
            *node = Node::Whole(new.into());
        }
    }
}
