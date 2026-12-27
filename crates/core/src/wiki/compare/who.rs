//! In which versions a change between two texts was made. It follows each block from version to
//! version by its place, so two with the same words stay apart.

use serde_json::Value;

use super::{Change, compare};

/// One step from a version to the next.
struct Step {
    /// For each block of the older text where it went, and whether it changed. `None` when it's gone.
    on: Vec<Option<(usize, bool)>>,
    /// For each block of the newer one where it came from.
    back: Vec<Option<(usize, bool)>>,
}

impl Step {
    fn of(changes: &[Change]) -> Step {
        let (mut on, mut back) = (Vec::new(), Vec::new());
        for change in changes {
            match change {
                Change::Added(_) => back.push(None),
                Change::Removed(_) => on.push(None),
                Change::Same(_) | Change::Changed { .. } => {
                    let is_changed = matches!(change, Change::Changed { .. });
                    let (old, new) = (on.len(), back.len());
                    on.push(Some((new, is_changed)));
                    back.push(Some((old, is_changed)));
                }
            }
        }
        Step { on, back }
    }
}

/// For each of `changes`, which are from the first to the last of `texts`, the places in `texts` of
/// the versions that made it, the oldest first.
pub fn who(texts: &[&Value], changes: &[Change]) -> Vec<Vec<usize>> {
    let steps = texts.windows(2);
    let steps: Vec<_> = steps.map(|it| Step::of(&compare(it[0], it[1]))).collect();
    let (mut old, mut new) = (0, 0);
    let all = changes.iter().map(|change| {
        let (from, to) = (old, new);
        old += usize::from(!matches!(change, Change::Added(_)));
        new += usize::from(!matches!(change, Change::Removed(_)));
        let mut made = Vec::new();
        match change {
            Change::Same(_) => {}
            Change::Removed(_) => {
                let mut at = from;
                for (step, it) in steps.iter().enumerate() {
                    match it.on.get(at).copied().flatten() {
                        Some((next, is_changed)) => {
                            made.extend(is_changed.then_some(step + 1));
                            at = next;
                        }
                        None => {
                            made.push(step + 1);
                            break;
                        }
                    }
                }
            }
            Change::Added(_) | Change::Changed { .. } => {
                let mut at = to;
                for (step, it) in steps.iter().enumerate().rev() {
                    match it.back.get(at).copied().flatten() {
                        Some((before, is_changed)) => {
                            made.extend(is_changed.then_some(step + 1));
                            at = before;
                        }
                        None => {
                            made.push(step + 1);
                            break;
                        }
                    }
                }
                made.reverse();
            }
        }
        made
    });
    all.collect()
}
