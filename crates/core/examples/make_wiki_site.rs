//! Adds a made-up local copy of Confluence to a folder, to measure Jirst with a lot of pages: 300
//! spaces, 20,000 pages of 24 KB on average, 3,000 blog posts, comments, files, labels, two drafts and
//! a database of 2,000 entries. It is the same every time. The first space has 17,010 of the pages, up to 9 levels
//! deep. Space 2 has what can go wrong: a page below one that you can't see, two that are each
//! other's parent, and hard titles.
//!
//! Run `make_site` first to have work items next to it. Without that it makes the sign-in too, and
//! Jira stays empty. At the end it prints how long the tree and a search take, which only means
//! something in a release build.
//!
//! JIRST_DIR=/some/folder cargo run --release -p jirst-core --example make_wiki_site
//!
//! With `-- measure` behind it, it only measures what is there.

use std::{
    env,
    error::Error,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use chrono::{DateTime, TimeDelta, Utc};
use jirst_core::{
    adf,
    edits::Person,
    model::{Account, Credentials, Token},
    notices::{Notice, NoticeKind, NoticeStore, Which},
    session::{self, Keychain, Session},
    site::SiteUrl,
    store::Store as JiraStore,
    wiki::{
        About, Comment, Content, Extras, FileOf, Kind, Layer, LayerKind, Life, Limits, PageStatus,
        Space, Store, Text, Version, Who,
        cql::Now,
        find::{self, Filters, Known, Search},
        notices::News,
    },
};
use serde_json::{Value, json};

const SITE: &str = "jirst-made-up-site";
/// The account of `make_site`.
const ME: &str = "made-up";
const SPACES: u64 = 300;
const PAGES: u64 = 20_000;
/// In every space but the first, which has the rest.
const PAGES_IN_SPACE: u64 = 10;
const POSTS: u64 = 3_000;
const POSTS_FROM: u64 = 1_000_000;
const COMMENTS_FROM: u64 = 2_000_000;
/// About the size of a page. ADF is some 24 KB for this many words.
const BLOCKS: u64 = 44;

const HARD_TITLES: [&str; 6] = [
    "Northwind Industries Holdings: how we onboard customers in Europe, the Middle East and Africa",
    "Q",
    "Поддержка клиентов",
    "顧客サポートと導入支援チーム",
    "Donaudampfschifffahrtsgesellschaftskapitän",
    "🚀 Growth & <b>Launch</b>",
];
const PEOPLE: [(&str, &str); 5] = [
    (ME, "Aleksandra Wiśniewska-Kowalczyk van den Heuvel"),
    ("kim", "Kim"),
    ("sam", "Sam Sample"),
    ("taro", "山田 太郎"),
    ("olena", "Олена Шевченко"),
];
const LABELS: [&str; 6] = ["vat", "design", "技術的負債", "how-to", "q1", "decision"];
const START: [&str; 20] = [
    "ro", "ka", "ven", "qui", "sta", "mer", "lo", "pri", "du", "tan", "fel", "gra", "hi", "jo",
    "ne", "bra", "ul", "zo", "wi", "sche",
];
const END: [&str; 15] = [
    "n", "tion", "ler", "m", "sta", "ding", "ver", "k", "lijk", "ro", "s", "ment", "da", "pe", "x",
];

/// Numbers that look random and are the same every time.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: u64) -> u64 {
        // SplitMix64.
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut it = self.0;
        it = (it ^ (it >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        it = (it ^ (it >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        (it ^ (it >> 31)) % sides
    }

    fn of<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.roll(all.len() as u64) as usize]
    }

    /// One of 6,000 words, some much more often than others.
    fn word(&mut self) -> String {
        let few = self.roll(20) + 1;
        let middle = self.roll(20) / few;
        let first = self.of(&START);
        format!("{first}{}{}", START[middle as usize], self.of(&END))
    }

    fn words(&mut self, count: u64) -> String {
        let words: Vec<String> = (0..count).map(|_| self.word()).collect();
        words.join(" ")
    }
}

fn now() -> DateTime<Utc> {
    DateTime::from_timestamp(1_796_032_800, 0).unwrap_or_default()
}

fn doc(id: u64, count: u64, dice: &mut Dice) -> Value {
    let mut place = 0;
    let mut local = || {
        place += 1;
        format!("{id:08x}{place:04x}")
    };
    let text = |words: String| json!([{"type": "text", "text": words}]);
    let paragraph = |local: String, words: String| json!({"type": "paragraph", "attrs": {"localId": local}, "content": text(words)});
    let mut blocks = Vec::new();
    for block in 0..count {
        blocks.push(match block % 11 {
            0 => json!({"type": "heading", "attrs": {"level": 1 + block % 3, "localId": local()},
                "content": text(dice.words(4))}),
            4 => {
                let items: Vec<Value> = (0..4)
                    .map(|_| {
                        let words = dice.words(9);
                        json!({"type": "listItem", "content": [paragraph(local(), words)]})
                    })
                    .collect();
                json!({"type": "bulletList", "content": items})
            }
            8 => {
                let rows: Vec<Value> = (0..4)
                    .map(|_| {
                        let cells: Vec<Value> = (0..3)
                            .map(|_| {
                                let words = dice.words(3);
                                json!({"type": "tableCell", "attrs": {"colspan": 1, "rowspan": 1},
                                    "content": [paragraph(local(), words)]})
                            })
                            .collect();
                        json!({"type": "tableRow", "content": cells})
                    })
                    .collect();
                json!({"type": "table", "attrs": {"localId": local()}, "content": rows})
            }
            _ => paragraph(local(), dice.words(45)),
        });
    }
    json!({"type": "doc", "version": 1, "content": blocks})
}

fn space(id: u64) -> Space {
    let name = match HARD_TITLES.get(id as usize - 1) {
        Some(name) => (*name).into(),
        None => format!("Space {id}"),
    };
    Space {
        id,
        key: format!("W{id}"),
        name,
        personal: id.is_multiple_of(10),
        archived: id.is_multiple_of(50),
        description: format!("What team {id} writes down"),
        home: Some(first_page(id)),
        categories: Some(match id % 3 {
            0 => vec!["product".into()],
            _ => vec![],
        }),
        starred: Some(id <= 3),
        operations: None,
    }
}

/// The overview of a space. Ids start above those of the spaces.
fn first_page(space: u64) -> u64 {
    let others = 1_000 + (space - 1) * PAGES_IN_SPACE;
    if space == 1 { 100_000 } else { others }
}

/// Everything about page number `at` of a space.
fn page(space: u64, at: u64, dice: &mut Dice) -> Content {
    let id = first_page(space) + at;
    // Three below each, which makes the first space deep enough.
    let parent = (at > 0).then(|| first_page(space) + (at - 1) / 3);
    let title = match HARD_TITLES.get(at as usize) {
        Some(title) if space == 2 => (*title).into(),
        _ if at == 0 => format!("Overview of {space}"),
        // The number is there because a title is unique in a space.
        _ => format!("{} {at}", dice.words(3)),
    };
    let made = now() - TimeDelta::minutes(400_000 + dice.roll(400_000) as i64);
    let changed = now() - TimeDelta::minutes(dice.roll(400_000) as i64);
    let edit = match at % 40 {
        9 => vec![ME.into()],
        _ => vec![],
    };
    let view = match at % 60 {
        11 => vec![ME.into(), "kim".into()],
        _ => vec![],
    };
    let who = |people| Who {
        people,
        groups: vec![],
    };
    let changed_by = dice.of(&PEOPLE).0;
    Content {
        id,
        kind: match at % 100 {
            41 => Kind::Folder,
            42 => Kind::Whiteboard,
            43 => Kind::Link,
            _ => Kind::Page,
        },
        space,
        parent,
        position: Some(at as i64 * 100),
        title,
        status: match at % 500 {
            499 => Life::Archived,
            _ => Life::Current,
        },
        version: Some(Version {
            number: 1 + dice.roll(30),
            at: changed,
        }),
        live: at % 25 == 7,
        made: Some(made),
        made_by: Some(dice.of(&PEOPLE).0.into()),
        owner: Some(dice.of(&PEOPLE).0.into()),
        changed_by: Some(changed_by.into()),
        extras: Some(Extras {
            emoji: (at % 6 == 1).then(|| "1f4a1".into()),
            labels: match dice.roll(4) {
                0 => vec![dice.of(&LABELS).into()],
                _ => vec![],
            },
            likes: dice.roll(40) / 10 * dice.roll(5),
            starred: at % 700 == 5,
            status: (at % 9 == 2).then(|| PageStatus {
                name: "In progress".into(),
                colour: "#2684ff".into(),
            }),
            ..Extras::default()
        }),
        limits: Some(Limits {
            view: who(view),
            edit: who(edit),
        }),
        contributed: (changed_by == ME).then_some(changed),
        operations: None,
    }
}

fn post(at: u64, dice: &mut Dice) -> Content {
    let space = if at.is_multiple_of(3) { 1 } else { 2 + at % 40 };
    Content {
        id: POSTS_FROM + at,
        kind: Kind::Blog,
        space,
        parent: None,
        position: None,
        title: format!("{} {at}", dice.words(4)),
        status: Life::Current,
        ..page(space, 1, dice)
    }
}

/// The sign-in of `make_site`, or a new one. Never that of a real site.
fn sign_in(dir: &Path) -> Result<Session, Box<dyn Error>> {
    if dir.join("session.json").exists() {
        let session = session::resume(dir, &Keychain)?.ok_or("the sign-in can't be read")?;
        if session.credentials.site != SiteUrl::parse(SITE)? {
            return Err("this folder holds the sign-in of a real site".into());
        }
        return Ok(session);
    }
    let credentials = Credentials {
        site: SiteUrl::parse(SITE)?,
        email: "sam@example.com".into(),
        token: Token::new("made-up"),
    };
    let account = Account {
        account_id: ME.into(),
        display_name: PEOPLE[0].1.into(),
    };
    Ok(session::remember(dir, &Keychain, credentials, account)?)
}

fn add_texts(store: &mut Store, all: &[Content], dice: &mut Dice) -> Result<usize, Box<dyn Error>> {
    let mut size = 0;
    for some in all.chunks(500) {
        let with_text = some
            .iter()
            .filter(|it| matches!(it.kind, Kind::Page | Kind::Blog));
        let texts: Vec<(u64, Text)> = with_text
            .map(|it| {
                let text = Text {
                    title: it.title.clone(),
                    // Some pages are short and some long.
                    doc: doc(it.id, BLOCKS / 4 + dice.roll(BLOCKS * 3 / 2), dice),
                    version: it.version,
                };
                (it.id, text)
            })
            .collect();
        size += texts
            .iter()
            .map(|it| it.1.doc.to_string().len())
            .sum::<usize>();
        store.put_texts(&texts)?;
    }
    Ok(size)
}

/// A database with every kind of field that has a value.
fn add_entries(store: &mut Store, id: u64, dice: &mut Dice) -> Result<(), Box<dyn Error>> {
    let states = ["New", "In talks", "Active", "Stopped"];
    let option = |at: usize| json!({"id": format!("s{at}"), "label": states[at]});
    let options: Vec<Value> = (0..states.len()).map(option).collect();
    let field = |id: &str, name: &str, kind: &str, settings: Value| json!({"id": id, "name": name, "type": kind, "settings": settings});
    let percent = json!({"format": {"type": "percent"}});
    let fields = vec![
        field("name", "Name", "text", json!({})),
        field("state", "State", "select", json!({"options": options})),
        field("owner", "Owner", "user", json!({})),
        field("costs", "Costs per year", "number", json!({})),
        field("discount", "Discount", "number", percent),
        field("renew", "Renew before", "date", json!({})),
        field("site", "Website", "hyperlink", json!({})),
        field("page", "Contract", "pageLink", json!({})),
        field("work", "Work", "jiraIssue", json!({})),
        field("approved", "Approved", "checkbox", json!({})),
        field("status", "Status of contract", "pageStatus", json!({})),
    ];
    let start = now().date_naive() - TimeDelta::days(200);
    let entries = (0..2_000).map(|at| {
        let is_empty = at % 9 == 8;
        let or_empty = |value: Value| if is_empty { Value::Null } else { value };
        let page = (first_page(1) + 1 + dice.roll(500)).to_string();
        let word = dice.word();
        json!({"id": format!("made-{at}"), "values": {
            "name": {"type": "text", "plain": format!("{} {at}", dice.words(2))},
            "state": {"type": "select", "value": or_empty(json!([option(dice.roll(4) as usize)]))},
            "owner": {"type": "user", "value": [{"accountId": dice.of(&PEOPLE).0}]},
            "costs": {"type": "number", "value": (dice.roll(900) * 100).to_string()},
            "discount": {"type": "number", "value": or_empty(json!(format!("0.{:02}", dice.roll(30))))},
            "renew": {"type": "date", "value":
                or_empty(json!((start + TimeDelta::days(dice.roll(600) as i64)).to_string()))},
            "site": {"type": "hyperlink", "value":
                [{"url": format!("https://{word}.example"), "label": word}]},
            "page": {"type": "pageLink", "value": or_empty(json!([{"contentId": page}]))},
            "work": {"type": "jiraIssue", "value": []},
            "approved": {"type": "checkbox", "value": at % 3 == 0},
            "status": {"type": "pageStatus", "value": null},
        }})
    });
    let entries = entries.collect();
    let views = vec![json!({"id": "v1", "name": "Contracts to renew", "type": "table"})];
    Ok(store.put_database(id, Some(fields), Some(entries), views, now())?)
}

fn comment(at: u64, page: &Content, dice: &mut Dice) -> Comment {
    let is_inline = at.is_multiple_of(3);
    let when = now() - TimeDelta::minutes(dice.roll(200_000) as i64);
    let words = dice.words(12);
    Comment {
        id: COMMENTS_FROM + at,
        page: page.id,
        parent: None,
        by: Some(dice.of(&PEOPLE).0.into()),
        at: when,
        version: Version {
            number: 1,
            at: when,
        },
        doc: json!({"type": "doc", "version": 1, "content": [{"type": "paragraph",
            "content": [{"type": "text", "text": words}]}]}),
        likes: Some(at % 4),
        liked: None,
        about: is_inline.then(|| About {
            mark: format!("made-up-{at}"),
            words: dice.word(),
            resolved: at.is_multiple_of(2),
            by: None,
            at: None,
        }),
    }
}

/// The middle one of 21 times, and the fastest, which says more on a busy computer.
fn time_of(mut f: impl FnMut() -> Result<usize, Box<dyn Error>>) -> Result<String, Box<dyn Error>> {
    let mut times: Vec<(Duration, usize)> = Vec::new();
    for _ in 0..21 {
        let start = Instant::now();
        let found = f()?;
        times.push((start.elapsed(), found));
    }
    times.sort();
    let (time, found) = times[10];
    let [middle, fastest] = [time, times[0].0].map(|it| it.as_secs_f64() * 1000.);
    Ok(format!(
        "{middle:.1} ms, fastest {fastest:.1} ms, {found} found"
    ))
}

fn main() -> Result<(), Box<dyn Error>> {
    // Asked for by name, so this never touches the folder of a real sign-in.
    let dir = PathBuf::from(env::var_os("JIRST_DIR").ok_or("set JIRST_DIR to a folder")?);
    let session = sign_in(&dir)?;
    let path = session.wiki_path();
    if env::args().any(|it| it == "measure") {
        return measure(&Store::read_only(&path, &session.db_key)?);
    }
    session::delete_copy(&path)?;
    // What sync writes down when the site has Confluence.
    JiraStore::open(&session.db_path, &session.db_key)?.set_setting("site.confluence", "true")?;
    let mut store = Store::open(&path, &session.db_key)?;
    let mut dice = Dice(42);

    store.put_people(&PEOPLE.map(|(id, name)| (id.into(), name.into())))?;
    store.put_spaces(&(1..=SPACES).map(space).collect::<Vec<_>>())?;
    let in_first = PAGES - (SPACES - 1) * PAGES_IN_SPACE;
    let mut all = Vec::new();
    for space in 1..=SPACES {
        let count = if space == 1 { in_first } else { PAGES_IN_SPACE };
        all.extend((0..count).map(|at| page(space, at, &mut dice)));
    }
    let second = first_page(2);
    for it in &mut all {
        match it.id.wrapping_sub(second) {
            // Below something that isn't in the copy.
            7 => it.parent = Some(9_999_999),
            8 => it.parent = Some(second + 9),
            9 => it.parent = Some(second + 8),
            _ => {}
        }
    }
    all.extend((0..POSTS).map(|at| post(at, &mut dice)));
    all.push(Content {
        kind: Kind::Database,
        title: "Suppliers".into(),
        ..page(1, in_first, &mut dice)
    });
    store.put_content(&all)?;
    let size = add_texts(&mut store, &all, &mut dice)?;

    let commented = all.iter().step_by(7).filter(|it| it.kind == Kind::Page);
    let comments = commented
        .zip(0..)
        .map(|(it, at)| comment(at, it, &mut dice));
    let comments: Vec<Comment> = comments.collect();
    store.put_comments(&comments)?;
    let files = all.iter().step_by(9).zip(1..).map(|(it, at)| FileOf {
        id: format!("att{at}"),
        page: it.id,
        name: format!("{}-{at}.png", dice.word()),
        kind: "image/png".into(),
        media: format!("made-up-{at}"),
        version: Version {
            number: 1,
            at: now(),
        },
        about: Default::default(),
    });
    let files: Vec<FileOf> = files.collect();
    store.put_files(&files)?;
    for (it, minutes) in all.iter().step_by(97).zip(0..) {
        store.visit(it.id, now() - TimeDelta::minutes(minutes * 50))?;
    }
    for (at, words) in [(1, "A sentence that isn't published"), (2, "Another one")] {
        let id = first_page(1) + at;
        let on = store.text(id)?.ok_or("no text")?;
        let mut text = Text {
            version: None,
            ..on.clone()
        };
        if let Some(blocks) = text.doc["content"].as_array_mut() {
            blocks.push(json!({"type": "paragraph", "content": [{"type": "text", "text": words}]}));
        }
        let draft = Layer {
            content: id,
            kind: LayerKind::Draft,
            on: Some(on),
            text,
            changed: now(),
        };
        store.put_layers(id, &[draft])?;
    }
    // For the time that a long page takes to open.
    let long = first_page(1) + 1498;
    let mut text = store.text(long)?.ok_or("no text")?;
    text.doc = doc(long, 2_000, &mut dice);
    store.put_text(long, &text)?;
    let suppliers = all.last().ok_or("no database")?.id;
    add_entries(&mut store, suppliers, &mut dice)?;
    // The third page shows it too.
    let page = first_page(1) + 2;
    let mut text = store.text(page)?.ok_or("no text")?;
    let site = SiteUrl::parse(SITE)?;
    let card = format!("{site}/wiki/spaces/{}/database/{suppliers}", space(1).key);
    if let Some(blocks) = text.doc["content"].as_array_mut() {
        blocks.insert(
            0,
            json!({"type": "embedCard", "attrs": {"url": card, "layout": "wide"}}),
        );
    }
    store.put_text(page, &text)?;
    store.add_notices(&notices(&all, &comments))?;
    drop(store);

    println!(
        "{PAGES} pages, {POSTS} blog posts, {SPACES} spaces, {} comments and {} files are ready",
        comments.len(),
        files.len()
    );
    println!(
        "{} KB of ADF in a text on average, {} MB on disk",
        size / (PAGES + POSTS) as usize / 1000,
        path.metadata()?.len() / 1_000_000
    );
    measure(&Store::read_only(&path, &session.db_key)?)
}

/// What others did, one of each kind for every few hundred pages.
fn notices(all: &[Content], comments: &[Comment]) -> Vec<Notice> {
    let mut notices = Vec::new();
    for (at, comment) in comments.iter().step_by(40).enumerate() {
        let id = comment.id;
        let (news, words) = match at % 7 {
            0 => (News::Mentioned { comment: Some(id) }, None),
            1 => (News::Commented { comment: id }, None),
            2 => (News::Changed, Some("changed this page")),
            3 => (News::Replied { comment: id }, None),
            4 => (
                News::Resolved { comment: id },
                Some("resolved your comment"),
            ),
            5 => (News::Liked, Some("3 people like this page")),
            _ => (News::Task, Some("Check the numbers with the supplier")),
        };
        let said = || adf::plain(&comment.doc).trim().to_string();
        let who = PEOPLE[1 + at % (PEOPLE.len() - 1)];
        notices.push(Notice {
            id: format!("made-up:{at}"),
            item: comment.page,
            kind: NoticeKind::Page(news),
            by: Some(Person {
                id: who.0.into(),
                name: who.1.into(),
                email: None,
            }),
            at: Utc::now() - TimeDelta::minutes(7 * (at * at) as i64),
            words: words.map_or_else(said, String::from),
            direct: !matches!(news, News::Changed | News::Liked),
            read: at % 5 == 4,
        });
    }
    // In the order of the pages that they are about, there would be only one space at the top.
    let count = all.len();
    for (at, notice) in notices.iter_mut().enumerate().filter(|it| it.0 % 3 == 1) {
        notice.item = all[(at * 1_237) % count].id;
    }
    notices
}

fn measure(store: &Store) -> Result<(), Box<dyn Error>> {
    let tree = time_of(|| {
        let tree = store.tree(1)?;
        Ok(tree.rows.len() + tree.other.len())
    })?;
    println!("tree of the first space: {tree}");
    // The start of a word that every text has, a phrase, a shorter start, two words, and a number
    // that few titles have.
    for typed in ["roro", "\"roron kakan\"", "sch", "roron kakan", "2077"] {
        let found = time_of(|| Ok(store.words(typed)?.len()))?;
        println!("words {typed:?}: {found}");
    }
    let mut known = None;
    let read = time_of(|| {
        let it = known.insert(Known::read(store)?);
        Ok(it.content.len())
    })?;
    println!("everything for search: {read}");
    let known = known.expect("it was read");
    for typed in [
        "r",
        "ro",
        "sch",
        "roron kakan",
        "\"roron kakan\"",
        "nothinglikeit",
    ] {
        let found = time_of(|| Ok(find::quick(store, &known, typed, 6)?.content.len()))?;
        println!("palette {typed:?}: {found}");
    }
    let now = Now {
        at: Utc::now(),
        zone: chrono_tz::Tz::UTC,
        me: ME.into(),
        week_start: None,
        space: None,
    };
    for words in ["ro", "roron kakan", "roron AND kakan"] {
        let search = Search::Filters(Filters {
            words: words.into(),
            ..Filters::default()
        });
        let found = time_of(|| {
            let found = find::advanced(store, &known, &search, &now)?;
            Ok(found.map_or(0, |it| it.hits.len()))
        })?;
        println!("page \"Search\" {words:?}: {found}");
    }
    let page = time_of(|| Ok(store.text(first_page(1) + 1)?.map_or(0, |_| 1)))?;
    println!("one text: {page}");
    let which = Which {
        direct: Some(true),
        unread_only: false,
    };
    let notices = time_of(|| Ok(store.notice_groups(which, 50)?.len()))?;
    println!("notifications: {notices}");
    Ok(())
}
