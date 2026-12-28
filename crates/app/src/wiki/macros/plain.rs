//! What the macros of a page show, as ordinary blocks for an export. Everything here is away from
//! the screen, and one macro can take Confluence seconds.

use std::{sync::Arc, thread};

use chrono::Utc;
use chrono_tz::Tz;
use gpui_kit::App;
use jirst_core::{
    adf::{self, Block, Inline, Macro},
    facts::Index,
    site::SiteUrl,
    wiki::{
        cql,
        macros::{self, NoResult, Out, Work},
    },
};
use serde_json::Value;

use super::{AT_ONCE, Answer, Convert, Job, jira};
use crate::{shell::Shell, wiki::copy::Away};

/// How often what a macro shows may have a macro in it.
const DEEPEST: usize = 5;

/// Works out macros without a screen.
pub struct Plain {
    site: SiteUrl,
    me: String,
    zone: Tz,
    copy: Away,
    converter: Option<Arc<Convert>>,
    work: jira::Copy,
    /// `None` when the work items of Jira aren't read, or can't be.
    index: Option<Index>,
}

impl Plain {
    pub fn new(shell: &Shell, zone: Tz, cx: &App) -> Plain {
        let session = shell.session();
        Plain {
            site: session.credentials.site.clone(),
            me: session.account.account_id.clone(),
            zone,
            copy: shell.wiki.copy.away(),
            converter: shell.wiki.macros.converter.borrow().clone(),
            work: jira::Copy::new(shell),
            index: shell.board_area.read(cx).index_outside_plans().cloned(),
        }
    }

    /// Each macro in this text with what it shows, also those in the result of another. One without
    /// a result isn't in it.
    pub fn results(
        &self,
        page: u64,
        doc: &Value,
        is_stopped: &(dyn Fn() -> bool + Sync),
    ) -> Vec<(Macro, Vec<Block>)> {
        let doc = Arc::new(doc.clone());
        let (mut seen, mut done) = (Vec::new(), Vec::new());
        let mut next = macros_in(&adf::read(&doc));
        for _ in 0..DEEPEST {
            next.retain(|it| {
                let is_new = !seen.contains(it);
                if is_new {
                    seen.push(it.clone());
                }
                is_new
            });
            if next.is_empty() || is_stopped() {
                break;
            }
            let new = self.work_out(page, &doc, &next, is_stopped);
            next = new.iter().flat_map(|it| macros_in(&it.1)).collect();
            done.extend(new);
        }
        done
    }

    fn work_out(
        &self,
        page: u64,
        doc: &Arc<Value>,
        all: &[Macro],
        is_stopped: &(dyn Fn() -> bool + Sync),
    ) -> Vec<(Macro, Vec<Block>)> {
        let has_work = all.iter().any(macros::is_about_work);
        let work = self.index.as_ref().filter(|_| has_work);
        let job = Job {
            page,
            site: self.site.clone(),
            doc: Some(doc.clone()),
            now: cql::Now {
                at: Utc::now(),
                zone: self.zone,
                me: self.me.clone(),
                week_start: None,
                space: None,
            },
            copy: self.copy.clone(),
            has_no_work: work.is_none(),
            work: work.map(|index| jira::Away {
                copy: self.work.clone(),
                index: index.clone(),
            }),
            lost_at: None,
            // Confluence has the whole report about action items.
            news: macros::TaskNews::default(),
        };
        // A copy that can't be read gives nothing, and then each macro is named as left out.
        let Ok(Some((answers, ..))) = job.run(all) else {
            return Vec::new();
        };
        let mut done = Vec::new();
        let mut asks = Vec::new();
        for (it, answer) in all.iter().zip(answers) {
            let Ok(Some(Answer {
                out, found, kept, ..
            })) = answer
            else {
                continue;
            };
            let instead = match (&out, found) {
                (_, Some((Work::Text(blocks), _))) => {
                    done.push((it.clone(), blocks));
                    continue;
                }
                // Only its own page can say what is in it, so there is a link to that.
                (Out::Ask | Out::Work(_), _) if macros::is_work_list(it) => {
                    done.extend(link_of(it).map(|link| (it.clone(), vec![link])));
                    continue;
                }
                // Confluence has a chart or a list as a table.
                (Out::Work(_), _) => out.plain(),
                (Out::Ask, _) => link_of(it).into_iter().collect(),
                _ => {
                    done.push((it.clone(), out.plain()));
                    continue;
                }
            };
            match kept {
                Some(kept) if kept.is_fresh => done.push((it.clone(), kept.blocks)),
                // An old result is better than none.
                kept => asks.push((it, kept.map_or(instead, |kept| kept.blocks))),
            }
        }
        for some in asks.chunks(AT_ONCE) {
            if is_stopped() {
                break;
            }
            let answers = thread::scope(|scope| {
                let asking = some
                    .iter()
                    .map(|(it, _)| scope.spawn(|| self.ask(it, page, doc)));
                let asking: Vec<_> = asking.collect();
                let answers = asking.into_iter().map(|it| it.join().ok().flatten());
                answers.collect::<Vec<_>>()
            });
            for ((it, instead), answer) in some.iter().zip(answers) {
                let blocks = answer.unwrap_or_else(|| instead.clone());
                if !blocks.is_empty() {
                    done.push(((*it).clone(), blocks));
                }
            }
        }
        done
    }

    fn ask(&self, it: &Macro, page: u64, doc: &Value) -> Option<Vec<Block>> {
        let converter = self.converter.as_ref()?;
        let mut copy = self.copy.clone();
        let asked: Result<_, NoResult> = converter(it, page, doc, &mut copy, Utc::now());
        asked
            .ok()
            .filter(|kept| !kept.is_unknown)
            .map(|kept| kept.blocks)
    }
}

/// The address that a macro has as the link that it also is.
fn link_of(it: &Macro) -> Option<Block> {
    let url = it.params.raw["url"].as_str()?.to_string();
    Some(Block::paragraph(vec![Inline::Link { url }]))
}

fn macros_in(blocks: &[Block]) -> Vec<Macro> {
    let mut all = Vec::new();
    adf::each_part(blocks, &mut |part| match part {
        adf::Part::Macro(it) => all.push(it.clone()),
        adf::Part::Text(_, text) => all.extend(text.iter().filter_map(|it| match it {
            Inline::Macro(it) => Some(it.clone()),
            _ => None,
        })),
        adf::Part::Media(_) => {}
    });
    all
}
