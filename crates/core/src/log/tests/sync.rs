use std::{
    collections::HashMap,
    path::PathBuf,
    time::{Duration, Instant},
};

use async_channel::Receiver;
use chrono::{TimeDelta, Utc};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::{POINTS, SPRINT, add_lists, go};
use crate::{
    api::ApiError,
    board::{Backlog, BoardKind, BoardSettings, LimitCounts},
    fake_jira::{ACCOUNT_ID, FakeJira, history, item},
    log::{Entry, Fields, HistoryState, Logged},
    model::{Account, RefKind},
    store::{DbKey, Store},
    sync::{SyncError, SyncEvent, SyncHandle, Syncer},
};

struct Setup {
    fake: FakeJira,
    syncer: Syncer,
    events: Receiver<SyncEvent>,
    path: PathBuf,
    key: DbKey,
    _dir: TempDir,
}

fn syncer(fake: &FakeJira, store: Store) -> (Syncer, Receiver<SyncEvent>) {
    let account = Account {
        account_id: ACCOUNT_ID.into(),
        display_name: "Sam".into(),
    };
    let (sender, events) = async_channel::unbounded();
    (Syncer::new(fake.client(), store, account, sender), events)
}

/// Work items 1 to `count`, where 1 changed last and 7 and 8 are mine. The first copy is done, and
/// no history is here.
fn setup(count: u64) -> Setup {
    let fake = FakeJira::start();
    let items = (1..=count).map(|id| {
        let mut item = item(id, TimeDelta::hours(id as i64));
        item["fields"]["status"] = json!({"id": "1", "name": "x"});
        if [7, 8].contains(&id) {
            item["fields"]["assignee"] = json!({"accountId": ACCOUNT_ID, "displayName": "Sam"});
        }
        item
    });
    fake.set_items(items.collect());
    let dir = tempfile::tempdir().unwrap();
    let (path, key) = (dir.path().join("copy.db"), DbKey::random().unwrap());
    let mut store = Store::open(&path, &key).unwrap();
    add_lists(&mut store);
    let lists = store.references_in_order(RefKind::Field).unwrap();
    let fields = lists.into_iter().map(|field| field.json);
    fake.set_references(RefKind::Field, fields.collect());
    fake.set_references(
        RefKind::Space,
        vec![json!({"id": "1", "key": "AB", "name": "One"})],
    );
    let (mut syncer, events) = syncer(&fake, store);
    syncer.first_copy(Utc::now).unwrap();
    let mut s = Setup {
        fake,
        syncer,
        events,
        path,
        key,
        _dir: dir,
    };
    s.fake.forget_requests();
    s.told();
    s
}

impl Setup {
    /// The items and states of the events about histories since the last time.
    fn told(&mut self) -> Vec<(usize, HistoryState)> {
        let all = std::iter::from_fn(|| self.events.try_recv().ok());
        let all = all.filter_map(|event| match event {
            SyncEvent::HistoryChanged { items, state } => Some((items.len(), state)),
            _ => None,
        });
        all.collect()
    }

    /// Fetches all there is, and gives the fields and work items of each request.
    fn fetch_all(&mut self) -> Vec<(Vec<String>, Vec<u64>)> {
        while self.syncer.history_due() == Some(Duration::ZERO) {
            self.syncer.fetch_history().unwrap();
        }
        self.fake.asked_histories()
    }

    fn log(&self, item: u64) -> Vec<Entry> {
        self.syncer.store.history_of(&[item]).unwrap().remove(0).1
    }

    fn fields(&self) -> Fields {
        Fields::load(&self.syncer.store).unwrap()
    }

    fn missing(&self) -> Vec<u64> {
        let first = self.fields().first();
        self.syncer.store.history_missing(&first, 9999).unwrap()
    }

    /// Someone changes the summary, and more.
    fn change(&self, id: u64, fields: Value) {
        self.fake.set_field(id, "summary", json!("Changed"));
        for (field, value) in fields.as_object().unwrap() {
            self.fake.set_field(id, field, value.clone());
        }
    }
}

fn state(known: usize, all: usize) -> HistoryState {
    HistoryState { known, all }
}

fn ago(hours: i64) -> chrono::DateTime<Utc> {
    Utc::now() - TimeDelta::hours(hours)
}

#[test]
fn newest_first_in_the_background() {
    let mut s = setup(1500);
    // The cards on the screen go before the rest.
    *s.syncer.cards.slot.lock().unwrap() = Some(vec![1450, 1500]);
    s.syncer.round().unwrap();
    let asked = s.fake.asked_histories();
    assert_eq!(asked.len(), 1, "one request per turn");
    assert_eq!(asked[0].0, s.fields().first());
    assert_eq!(asked[0].1.len(), 1000);
    assert_eq!(asked[0].1[..4], [1450, 1500, 1, 2]);
    assert_eq!(s.told(), [(1000, state(1000, 1500))]);

    // An edit goes first.
    s.syncer
        .store
        .add_edit(1, go("1", "2"), Utc::now())
        .unwrap();
    s.fake.forget_requests();
    s.syncer.between_rounds().unwrap();
    let requests = s.fake.requests();
    let place = |part: &str| requests.iter().position(|it| it.contains(part));
    let (edit, history) = (place("/issue/1"), place("changelog"));
    assert!(edit.is_some() && edit < history, "{requests:?}");
    assert!(s.told().contains(&(500, state(1500, 1500))));
    assert_eq!(s.missing(), Vec::<u64>::new());
}

#[test]
fn does_not_wait_for_the_next_round() {
    let Setup {
        fake,
        syncer,
        events,
        _dir,
        ..
    } = setup(2100);
    let start = Instant::now();
    let sync = SyncHandle::start(syncer);
    let mut last = state(0, 0);
    while last != state(2100, 2100) {
        assert!(start.elapsed() < Duration::from_secs(14), "{last:?}");
        match events.try_recv() {
            Ok(SyncEvent::HistoryChanged { state, .. }) => last = state,
            Ok(_) => {}
            Err(_) => std::thread::sleep(Duration::from_millis(5)),
        }
    }
    sync.stop();
    assert_eq!(fake.asked_histories().len(), 3);
}

#[test]
fn goes_on_after_a_restart() {
    let mut s = setup(1100);
    s.syncer.fetch_history().unwrap();
    s.fake.asked_histories();
    let store = Store::open(&s.path, &s.key).unwrap();
    (s.syncer, s.events) = syncer(&s.fake, store);
    let asked = s.fetch_all();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].1, (1001..=1100).collect::<Vec<_>>());
}

#[test]
fn comes_along_with_changes() {
    let mut s = setup(100);
    s.fetch_all();
    for id in 11..=40 {
        s.change(id, json!({}));
    }
    s.fake
        .set_histories(vec![(13, history(9, ago(0), &[("status", "2", "1")]))], 3);
    while s.events.try_recv().is_ok() {}
    s.syncer.round().unwrap();
    let asked = s.fetch_all();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].1.len(), 30);
    let events: Vec<_> = std::iter::from_fn(|| s.events.try_recv().ok()).collect();
    let place = |is: fn(&SyncEvent) -> bool| events.iter().position(is).unwrap();
    let changed = place(|it| matches!(it, SyncEvent::WorkItemsChanged { .. }));
    assert!(changed < place(|it| matches!(it, SyncEvent::HistoryChanged { .. })));
    let log = s.log(13);
    assert_eq!(log[0].by.as_ref().unwrap().name, "Kim");
    assert_eq!(
        (log.len(), log[0].id, &log[0].field),
        (1, 9, &Logged::Status)
    );
    s.syncer.round().unwrap();
    assert_eq!(s.fetch_all(), []);
}

#[test]
fn every_page_before_saving() {
    let mut s = setup(3);
    let versions = ("fixVersions", "5", "");
    let more = ("fixVersions", "", "6");
    let moved = history(7, ago(3), &[("status", "2", "1"), versions, more]);
    let later = history(8, ago(2), &[(POINTS, "2.5", "3"), (SPRINT, "21", "21, 22")]);
    // One field per page, and the newest change first.
    s.fake
        .set_histories(vec![(1, later), (2, moved.clone()), (1, moved)], 1);
    s.fake.before_history(2, |fake| fake.fail_next(500, &[]));
    s.syncer.fetch_history().unwrap();
    assert_eq!(s.fake.asked_histories().len(), 2);
    assert_eq!((s.missing().len(), s.log(1).len()), (3, 0));
    assert!(s.syncer.history_due().unwrap() > Duration::from_secs(60));

    s.syncer.histories.not_before = None;
    assert_eq!(s.fetch_all().len(), 8);
    let log: Vec<_> = s.log(1);
    let log = log.iter().map(|it| {
        let text = |value: &Option<String>| value.clone().unwrap_or_default();
        format!(
            "{} {:?} {}>{}",
            it.id,
            it.field,
            text(&it.from),
            text(&it.to)
        )
    });
    let points = format!("8 Estimate(\"{POINTS}\") 2.5>3");
    assert_eq!(
        log.collect::<Vec<_>>(),
        [
            "7 FixVersions 5>",
            "7 FixVersions >6",
            "7 Status 2>1",
            "8 Sprint 21>21, 22",
            &points,
        ]
    );
    assert_eq!(s.log(2).len(), 3);
}

#[test]
fn without_an_answer() {
    let mut s = setup(2);
    // Deleted since the last time.
    s.fake.remove_item(2);
    assert_eq!(s.fetch_all().len(), 1);
    assert_eq!(s.missing(), Vec::<u64>::new());
    assert!(s.syncer.store.status_history(1).unwrap().is_some());
    s.syncer.round().unwrap();
    assert_eq!(s.fetch_all(), []);
}

fn board(estimate: &str) -> BoardSettings {
    BoardSettings {
        id: "3".into(),
        kind: BoardKind::Scrum,
        filter: None,
        filter_id: None,
        sub_filter: None,
        columns: vec![],
        limits: LimitCounts::None,
        custom_filters: vec![],
        sprints: vec![],
        backlog: Backlog::None,
        rank_field: String::new(),
        estimate: Some(estimate.into()),
    }
}

#[test]
fn at_most_ten_fields() {
    let mut s = setup(8);
    let me = json!({"accountId": ACCOUNT_ID, "displayName": "Sam"});
    let kim = json!({"accountId": "kim", "displayName": "Kim"});
    // What was mine already isn't news.
    let asked = s.fetch_all();
    let first = s.fields().first();
    assert!(first.len() == 10 && asked.iter().all(|(fields, _)| *fields == first));

    s.change(1, json!({"assignee": me}));
    s.change(2, json!({"reporter": me}));
    s.change(3, json!({"watches": {"isWatching": true}}));
    s.change(
        4,
        json!({"assignee": kim, "watches": {"isWatching": false}}),
    );
    s.change(8, json!({"assignee": kim}));
    s.syncer.round().unwrap();
    let mut asked = s.fetch_all();
    let mut ids = |second: bool| -> Vec<u64> {
        let fields = if second {
            s.fields().second()
        } else {
            s.fields().first()
        };
        let at = asked
            .iter()
            .position(|(asked, _)| *asked == fields)
            .unwrap();
        let mut ids = asked.remove(at).1;
        ids.sort();
        ids
    };
    assert_eq!(
        (ids(true), ids(false)),
        (vec![1, 2, 3, 8], vec![1, 2, 3, 4, 8])
    );
    assert_eq!(asked, []);

    // A board with its estimates in another field, and one that has them in a field of the first.
    let mut other = board("customfield_10052");
    s.syncer.store.save_board(&other, &[]).unwrap();
    other.id = "4".into();
    other.estimate = Some(POINTS.into());
    s.syncer.store.save_board(&other, &[]).unwrap();
    s.syncer.send(SyncEvent::BoardChanged { id: "3".into() });
    let asked = s.fetch_all();
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].0, ["customfield_10052"]);
    assert_eq!(asked[0].1.len(), 8);
}

#[test]
fn error_on_one() {
    let mut s = setup(100);
    s.fake.refuse_history(Some(37));
    let asked = s.fetch_all();
    assert_eq!(s.missing(), [37]);
    assert!(asked.len() <= 15, "{}", asked.len());
    let due = s.syncer.history_due().unwrap();
    assert!(due > Duration::from_secs(59 * 60) && due <= Duration::from_secs(60 * 60));
    // Others go on.
    s.change(5, json!({}));
    s.syncer.round().unwrap();
    assert_eq!(s.fetch_all().len(), 1);
    assert_eq!(s.missing(), [37]);

    s.fake.refuse_history(None);
    for retry in s.syncer.histories.refused.values_mut() {
        *retry = Instant::now();
    }
    assert_eq!(s.fetch_all().len(), 1);
    assert_eq!(s.missing(), Vec::<u64>::new());
}

#[test]
fn many_refused_in_a_row() {
    let mut s = setup(1100);
    for _ in 0..26 {
        s.fake.fail_next(400, &[]);
    }
    // The first 1,000 wait, and the others go on.
    assert_eq!(s.fetch_all().len(), 27);
    assert_eq!(s.missing().len(), 1000);
    let half = Duration::from_secs(30 * 60);
    let due = s.syncer.history_due().unwrap();
    assert!(due > half - Duration::from_secs(60) && due <= half);
    // Other cards don't make it ask again.
    s.syncer.histories.look = true;
    assert_eq!(s.fetch_all().len(), 0);
    // The ones that were found are left out the next time.
    let found = |s: &Setup| {
        let all = s.syncer.histories.refused.values();
        all.filter(|it| **it > Instant::now() + half).count()
    };
    let singles = found(&s);
    assert!(singles > 5, "{singles}");
    for retry in s.syncer.histories.refused.values_mut() {
        *retry -= half;
    }
    assert_eq!(s.fetch_all().len(), 1);
    assert_eq!(s.missing().len(), singles);
    // Another error doesn't lose them.
    for retry in s.syncer.histories.refused.values_mut() {
        *retry = Instant::now();
    }
    s.fake.fail_next(500, &[]);
    s.syncer.fetch_history().unwrap();
    assert!(s.syncer.history_due().is_some());
}

#[test]
fn waits_and_dead_token() {
    let mut s = setup(3);
    s.fake
        .before_history(1, |fake| fake.fail_next(429, &[("Retry-After", "7")]));
    let result = s.syncer.fetch_history();
    let wait = Duration::from_secs(7);
    assert!(matches!(result, Err(SyncError::Api(ApiError::SlowDown { wait: it })) if it == wait));
    s.syncer.client.forget_wait();
    // Without an account there are no changes, and that isn't the same as none.
    s.fake.answer_as_anonymous(true);
    let result = s.syncer.fetch_history();
    assert!(matches!(result, Err(SyncError::Api(ApiError::SignIn))));
    assert_eq!(s.missing().len(), 3);
    s.fake.answer_as_anonymous(false);
    s.fetch_all();
    assert_eq!(s.missing().len(), 0);
}

#[test]
fn takes_over_moves_for_the_cards() {
    let mut s = setup(2);
    s.fake.set_histories(
        vec![
            (1, history(8, ago(5), &[("status", "2", "1")])),
            (1, history(7, ago(9), &[("status", "1", "2")])),
        ],
        3,
    );
    s.fetch_all();
    let index = crate::facts::Index::load(&s.syncer.store).unwrap();
    let moves = |id| {
        let all = index.status_changes(id).unwrap().iter();
        all.map(|it| format!("{}{}", it.from, it.to))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        (moves(1), moves(2)),
        (vec!["12".into(), "21".into()], vec![])
    );
}

/// Run with `--release -- --ignored --nocapture`.
#[test]
#[ignore = "measures time, so it needs a release build"]
fn first_history_in_time() {
    let mut s = setup(10_000);
    let changes = (1..=10_000u64).flat_map(|id| {
        let change = move |n: u64| {
            let field = ["status", SPRINT, POINTS][n as usize % 3];
            (
                id,
                history(id * 100 + n, ago(n as i64), &[(field, "1", "2")]),
            )
        };
        (1..=10).map(change)
    });
    s.fake.set_histories(changes.collect(), 10_000);
    let mut slowest = Duration::ZERO;
    let start = Instant::now();
    while s.syncer.history_due() == Some(Duration::ZERO) {
        let start = Instant::now();
        s.syncer.fetch_history().unwrap();
        slowest = slowest.max(start.elapsed());
    }
    println!(
        "10,000 histories in {:?}, one request at most {slowest:?}",
        start.elapsed()
    );
    assert_eq!(s.missing().len(), 0);
    let counts: HashMap<u64, usize> = [(1, s.log(1).len())].into();
    assert_eq!(counts[&1], 10);
}

#[test]
fn all_of_it_for_a_screen() {
    let mut s = setup(30);
    s.fetch_all();
    let store = |s: &Setup| s.syncer.store.without_history(&[3, 4, 999]).unwrap();
    assert_eq!(store(&s), [3, 4]);
    // Later is soon enough for something that nobody waits for.
    s.syncer.histories.not_before = Some(Instant::now() + Duration::from_secs(60));
    *s.syncer.histories.slot.lock().unwrap() = vec![3, 4];
    s.syncer.between_rounds().unwrap();
    let asked = s.fake.asked_histories();
    assert_eq!(asked, [(s.fields().second(), vec![3, 4])]);
    assert!(store(&s).is_empty());

    // Also when nothing is here yet: then the first set comes for these before the others.
    let mut s = setup(30);
    *s.syncer.histories.slot.lock().unwrap() = vec![20, 21];
    let asked = s.fetch_all();
    let of_screen = |(_, items): &(Vec<String>, Vec<u64>)| items.contains(&20);
    let asked: Vec<_> = asked.into_iter().filter(of_screen).collect();
    assert!(asked[0].0 == s.fields().second() && asked[1].0 == s.fields().first());
    assert_eq!(asked[1].1[..2], [20, 21]);
}
