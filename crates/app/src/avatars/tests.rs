use std::{
    collections::HashSet,
    io::Cursor,
    sync::{Mutex, atomic::AtomicBool, atomic::Ordering},
};

use gpui_kit::{Bounds, Pixels, TestAppContext, test::TestWindowExt};
use jirst_core::{
    api::ApiError,
    ask::{Among, FormField, Questions, Threads},
    edits::{Person, Transition},
    query::{Columns, Suggestion},
};
use serde_json::{Value, json};

use super::*;
use crate::{
    board::tests::{TO_DO, changed, item, news, settings, start, store},
    testing::TestApp,
};

type Answer<T> = Result<T, ApiError>;

/// Gives everyone the same picture, unless it is offline.
#[derive(Default)]
struct Fake {
    asked: Mutex<Vec<String>>,
    offline: AtomicBool,
}

impl Questions for Fake {
    fn avatar(&self, address: &str) -> Answer<Vec<u8>> {
        self.asked.lock().unwrap().push(address.into());
        match self.offline.load(Ordering::Relaxed) {
            true => Err(ApiError::Offline),
            false => Ok(picture()),
        }
    }
    fn transitions(&self, _: u64) -> Answer<Vec<Transition>> {
        unreachable!()
    }
    fn form(&self, _: u64, _: &str) -> Answer<Vec<FormField>> {
        unreachable!()
    }
    fn assignable(&self, _: Among<'_>, _: &str) -> Answer<Vec<Person>> {
        unreachable!()
    }
    fn mentionable(&self, _: Among<'_>, _: &str) -> Answer<Vec<Person>> {
        unreachable!()
    }
    fn query(&self, _: &str, _: u32) -> Answer<Vec<u64>> {
        unreachable!()
    }
    fn query_page(&self, _: &str, _: Option<&str>) -> Answer<(Vec<u64>, Option<String>)> {
        unreachable!()
    }
    fn check(&self, _: &str) -> Answer<Vec<String>> {
        unreachable!()
    }
    fn suggestions(&self, _: &str, _: &str, _: Option<&str>) -> Answer<Vec<Suggestion>> {
        unreachable!()
    }
    fn columns(&self, _: Option<&str>) -> Answer<Columns> {
        unreachable!()
    }
    fn find_key(&self, _: &str) -> Answer<Option<u64>> {
        unreachable!()
    }
    fn pictures(&self, _: u64, _: Option<&str>) -> Answer<Vec<String>> {
        unreachable!()
    }
    fn threads(&self, _: u64) -> Answer<Threads> {
        unreachable!()
    }
    fn file(&self, _: &str, _: bool) -> Answer<Vec<u8>> {
        unreachable!()
    }
}

fn picture() -> Vec<u8> {
    let mut bytes = Cursor::new(Vec::new());
    let picture = image::RgbImage::from_pixel(48, 48, image::Rgb([200, 30, 30]));
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn who(id: &str, address: &str) -> Value {
    let pictures = json!({"48x48": address});
    json!({"assignee": {"accountId": id, "displayName": "Kim Lee", "avatarUrls": pictures}})
}

fn address(id: usize) -> String {
    format!("https://x.atl-paas.net/{id}")
}

/// Answers from here on, and forgets what was found before.
fn jira(app: &mut TestApp) -> Arc<Fake> {
    let fake = Arc::new(Fake::default());
    let to_ask = fake.clone();
    app.cx.update(|cx| {
        let this = cx.global_mut::<Avatars>();
        this.source.questions = Some(to_ask);
        this.found.clear();
    });
    fake
}

fn asked(fake: &Fake) -> Vec<String> {
    fake.asked.lock().unwrap().clone()
}

fn has_picture(app: &mut TestApp, id: &str) -> bool {
    app.cx.update(|cx| Avatars::picture(id, cx)).is_some()
}

fn bounds(app: &mut TestApp) -> Bounds<Pixels> {
    app.window(|window, _| window.find("person").bounds())
}

#[gpui_kit::test]
fn one_request_per_person(cx: &mut TestAppContext) {
    let items = (1..=500).map(|id| {
        let person = id as usize % 12;
        item(id, TO_DO, who(&format!("p{person}"), &address(person)))
    });
    let mut app = start(cx, settings("10"), items.collect());
    let fake = jira(&mut app);
    app.cx.update(|cx| {
        for id in 0..500 {
            Avatars::picture(&format!("p{}", id % 12), cx);
        }
        let this = cx.global::<Avatars>();
        assert_eq!((this.busy, this.waiting.len()), (LANES, 8));
    });
    app.settle();
    let asked = asked(&fake);
    assert_eq!(asked.len(), 12);
    assert_eq!(asked.iter().collect::<HashSet<_>>().len(), 12);
    assert!((0..12).all(|id| has_picture(&mut app, &format!("p{id}"))));
}

#[gpui_kit::test]
fn falls_back(cx: &mut TestAppContext) {
    let items = vec![item(1, TO_DO, who("kim", &address(1)))];
    let mut app = start(cx, settings("10"), items);
    let fake = jira(&mut app);
    fake.offline.store(true, Ordering::Relaxed);
    let before = bounds(&mut app);
    app.settle();
    assert!(!has_picture(&mut app, "kim"));
    assert_eq!(asked(&fake).len(), 1);
    // It doesn't ask for every frame.
    bounds(&mut app);
    app.settle();
    assert_eq!(asked(&fake).len(), 1);

    let fake = jira(&mut app);
    bounds(&mut app);
    app.settle();
    assert!(has_picture(&mut app, "kim"));
    assert_eq!(bounds(&mut app), before);
    assert_eq!(asked(&fake), [address(1)]);

    // It is on this computer now, also without a connection.
    let fake = jira(&mut app);
    fake.offline.store(true, Ordering::Relaxed);
    bounds(&mut app);
    app.settle();
    assert!(has_picture(&mut app, "kim"));
    assert_eq!(asked(&fake), Vec::<String>::new());

    // Someone with a new picture has a new address.
    store(&mut app, |store| {
        let new = item(1, TO_DO, who("kim", &address(2)));
        store.save_work_items(&[new]).unwrap();
    });
    let fake = jira(&mut app);
    news(&mut app, changed(&[1]));
    bounds(&mut app);
    app.settle();
    assert_eq!(asked(&fake), [address(2)]);
}

#[gpui_kit::test]
fn gravatar_is_never_asked(cx: &mut TestAppContext) {
    let url = "https://secure.gravatar.com/avatar/1?d=https%3A%2F%2Fx.atl-paas.net%2F1.png";
    let mut app = start(cx, settings("10"), vec![item(1, TO_DO, who("kim", url))]);
    let fake = jira(&mut app);
    bounds(&mut app);
    app.settle();
    assert!(!has_picture(&mut app, "kim"));
    assert_eq!(asked(&fake), Vec::<String>::new());
}

/// The picture is there while Jira is asked for a new one, and stays when that fails.
#[gpui_kit::test]
fn old_one_shows_meanwhile(cx: &mut TestAppContext) {
    let items = vec![item(1, TO_DO, who("kim", &address(1)))];
    let mut app = start(cx, settings("10"), items);
    let session = app
        .cx
        .read(|cx| cx.global::<Avatars>().source.session.clone());
    let yesterday = Kept {
        bytes: Some(picture()),
        again: Utc::now() - TimeDelta::days(1),
    };
    let mut files = Files::open(&session).unwrap();
    files.keep_avatar(&address(1), &yesterday).unwrap();
    drop(files);
    let fake = jira(&mut app);
    fake.offline.store(true, Ordering::Relaxed);
    bounds(&mut app);
    app.settle();
    assert!(has_picture(&mut app, "kim"));
    assert_eq!(asked(&fake).len(), 1);
    // Once it is time again, the next frame asks.
    let again = |app: &mut TestApp| {
        app.cx.update(|cx| {
            let found = &mut cx.global_mut::<Avatars>().found;
            found.get_mut(&address(1)).unwrap().again = Some(Utc::now());
        });
        bounds(app);
        app.settle();
    };
    fake.offline.store(false, Ordering::Relaxed);
    again(&mut app);
    assert_eq!(asked(&fake).len(), 2);
    assert!(has_picture(&mut app, "kim"));
    let next = app
        .cx
        .read(|cx| cx.global::<Avatars>().found[&address(1)].again);
    assert!(next.unwrap() > Utc::now() + TimeDelta::days(29));
}
