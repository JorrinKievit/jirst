//! What someone is still writing in comments, for all pages. There is one text per place, also when
//! a page is open twice, and it is stored until it is sent or thrown away.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use gpui_kit::{Context, Task};
use jirst_core::{edits::is_new, store::StoreError, wiki::Store};
use serde_json::Value;

use super::copy::WikiCopy;

/// At most this much of what someone typed is gone when Jirst stops.
const STORE_AFTER: Duration = Duration::from_secs(1);
/// After the copy didn't take it.
const AGAIN: Duration = Duration::from_secs(3);

/// A page, and the name of a place on it.
pub type Key = (u64, String);

/// The number of the text that the copy had last at a place. Whoever writes there keeps this locked,
/// so an older text never comes over a newer one.
pub type Written = Arc<Mutex<u64>>;

struct Late {
    key: Key,
    text: Option<Value>,
    number: u64,
    written: Written,
}

#[derive(Default)]
struct Half {
    /// `None` when it was sent or thrown away.
    text: Option<Value>,
    /// Rises with every change.
    number: u64,
    /// The one that the copy has.
    stored: u64,
    /// It is being sent.
    is_busy: bool,
    written: Written,
}

pub struct Halves {
    copy: WikiCopy,
    all: HashMap<Key, Half>,
    /// The real ids of pages and comments that had a temporary one.
    real: HashMap<u64, u64>,
    last: u64,
    _timer: Option<Task<()>>,
    storing: Option<Task<()>>,
}

impl Halves {
    pub fn new(copy: WikiCopy) -> Halves {
        Halves {
            copy,
            all: HashMap::new(),
            real: HashMap::new(),
            last: 0,
            _timer: None,
            storing: None,
        }
    }

    fn next(&mut self) -> u64 {
        self.last += 1;
        self.last
    }

    /// Every other function goes through this, so one place never has two names.
    fn name(&self, (page, place): &Key) -> Key {
        let real = |id: u64| self.real.get(&id).copied().unwrap_or(id);
        let place = match place.split_once(' ') {
            Some((what, id)) => match id.parse() {
                Ok(id) => format!("{what} {}", real(id)),
                Err(_) => place.clone(),
            },
            None => place.clone(),
        };
        (real(*page), place)
    }

    /// The temporary ids that texts are about.
    pub fn temporary(&self) -> Vec<u64> {
        let ids = self.all.keys().flat_map(|(page, place)| {
            let id = place.split_once(' ').and_then(|it| it.1.parse().ok());
            [Some(*page), id]
        });
        ids.flatten().filter(|it| is_new(*it)).collect()
    }

    /// These got a real id. Before [`Halves::read`], which has those names already.
    pub fn learn(&mut self, real: &HashMap<u64, u64>) {
        self.real.extend(real.iter().filter(|(was, id)| was != id));
        for (key, half) in std::mem::take(&mut self.all) {
            let key = self.name(&key);
            match self.all.remove(&key) {
                Some(other) if other.number > half.number => self.all.insert(key, other),
                _ => self.all.insert(key, half),
            };
        }
    }

    /// What the copy has of a page. What is known already is newer.
    pub fn read(&mut self, page: u64, stored: Vec<(String, Value)>) {
        for (place, text) in stored {
            let key = self.name(&(page, place));
            if !self.all.contains_key(&key) {
                let number = self.next();
                let half = Half {
                    text: Some(text),
                    number,
                    stored: number,
                    ..Half::default()
                };
                self.all.insert(key, half);
            }
        }
    }

    /// The places of a page where someone is writing.
    pub fn places(&self, page: u64) -> Vec<String> {
        let page = self.name(&(page, String::new())).0;
        let all = self.all.iter();
        let all = all.filter(|(key, it)| key.0 == page && it.text.is_some());
        let mut all: Vec<_> = all.map(|(key, _)| key.1.clone()).collect();
        all.sort();
        all
    }

    pub fn text(&self, key: &Key) -> Option<&Value> {
        self.all.get(&self.name(key))?.text.as_ref()
    }

    /// Zero for a place where nobody wrote.
    pub fn number(&self, key: &Key) -> u64 {
        self.all.get(&self.name(key)).map_or(0, |it| it.number)
    }

    pub fn is_busy(&self, key: &Key) -> bool {
        self.all.get(&self.name(key)).is_some_and(|it| it.is_busy)
    }

    /// Someone typed. Gives the number of this text.
    pub fn set(&mut self, key: &Key, text: Option<Value>, cx: &mut Context<Self>) -> u64 {
        let number = self.next();
        let name = self.name(key);
        let half = self.all.entry(name).or_default();
        (half.text, half.number) = (text, number);
        self.wait(STORE_AFTER, cx);
        number
    }

    /// It is on its way. The answer is for whoever writes it.
    pub fn start(&mut self, key: &Key, cx: &mut Context<Self>) -> Written {
        cx.notify();
        let name = self.name(key);
        let half = self.all.entry(name).or_default();
        half.is_busy = true;
        half.written.clone()
    }

    /// `sent` is the number of the text that went, and `None` when none did. `false` when someone
    /// typed on after that.
    pub fn finish(&mut self, key: &Key, sent: Option<u64>, cx: &mut Context<Self>) -> bool {
        let number = self.next();
        let name = self.name(key);
        let half = self.all.entry(name).or_default();
        half.is_busy = false;
        let is_all = sent == Some(half.number);
        if is_all {
            (half.text, half.number, half.stored) = (None, number, number);
        }
        if !self.late(false).is_empty() {
            self.wait(STORE_AFTER, cx);
        }
        cx.notify();
        is_all
    }

    fn wait(&mut self, time: Duration, cx: &mut Context<Self>) {
        self._timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(time).await;
            let _ = this.update(cx, |this, cx| this.store(cx));
        }));
    }

    /// What the copy doesn't have yet.
    fn late(&self, with_busy: bool) -> Vec<Late> {
        let all = self.all.iter();
        let late = all.filter(|(_, it)| it.stored < it.number && (with_busy || !it.is_busy));
        let late = late.map(|(key, it)| Late {
            key: key.clone(),
            text: it.text.clone(),
            number: it.number,
            written: it.written.clone(),
        });
        late.collect()
    }

    fn stored(&mut self, late: &[(Key, u64)]) {
        for (key, number) in late {
            let name = self.name(key);
            if let Some(half) = self.all.get_mut(&name) {
                half.stored = half.stored.max(*number);
            }
        }
    }

    /// Everything that isn't in the copy yet, in the background.
    pub fn store(&mut self, cx: &mut Context<Self>) {
        let late = self.late(false);
        if late.is_empty() || self.storing.is_some() {
            return;
        }
        let numbers = numbers(&late);
        let storing = self.copy.write(move |store| store_all(store, &late), cx);
        self.storing = Some(cx.spawn(async move |this, cx| {
            let done = storing.await;
            let _ = this.update(cx, |this, cx| {
                this.storing = None;
                match done {
                    Some(Ok(())) => this.stored(&numbers),
                    _ => return this.wait(AGAIN, cx),
                }
                // Someone can have typed meanwhile.
                if !this.late(false).is_empty() {
                    this.wait(STORE_AFTER, cx);
                }
                cx.notify();
            });
        }));
    }

    /// The same for when there is no later. Also of what is being sent, because that can fail, and
    /// someone can have typed on. It waits for a write that is busy with it.
    pub fn store_now(&mut self) {
        let late = self.late(true);
        if late.is_empty() {
            return;
        }
        let act = |store: &mut Store| store_all(store, &late);
        if let Some(Ok(())) = self.copy.write_now(act) {
            self.stored(&numbers(&late));
        }
    }
}

fn numbers(late: &[Late]) -> Vec<(Key, u64)> {
    late.iter().map(|it| (it.key.clone(), it.number)).collect()
}

fn store_all(store: &mut Store, late: &[Late]) -> Result<(), StoreError> {
    for it in late {
        let mut written = it.written.lock().unwrap_or_else(PoisonError::into_inner);
        if *written < it.number {
            store.set_half_comment(it.key.0, &it.key.1, it.text.as_ref())?;
            *written = it.number;
        }
    }
    Ok(())
}
