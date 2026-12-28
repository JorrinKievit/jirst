use serde_json::json;

use super::*;
use crate::{
    fake_wiki::{Trouble, doc},
    wiki::{
        calls::operations_in,
        editing::Writing,
        edits::{
            Agreed, Why, WikiState,
            tests::{Page, page},
        },
    },
};

fn spot(page: &Page, make: MakeAs, parent: Option<u64>) -> Spot {
    Spot {
        make,
        space: page.it.space,
        parent,
    }
}

fn start(page: &mut Page, make: MakeAs, parent: Option<u64>) -> u64 {
    let (now, spot) = (page.now(), spot(page, make, parent));
    page.store().start_draft(&spot, "", now).unwrap().unwrap()
}

/// Types this in an editor, and closes it.
fn write(page: &mut Page, id: u64, title: &str, doc: Value) {
    let now = page.now();
    let (mut writing, _) = Writing::open(page.store(), id).unwrap().unwrap();
    let text = Text {
        title: title.into(),
        doc,
        version: None,
    };
    writing.store(page.store(), &text, now).unwrap();
}

fn create(page: &mut Page, id: u64) -> Result<i64, NotNow> {
    let now = page.now();
    let place = page.store().draft_place(id).unwrap().unwrap();
    page.store().create(id, &place.spot, "", now).unwrap()
}

fn parent_in_tree(page: &mut Page, id: u64) -> Option<u64> {
    let space = page.it.space;
    let tree = page.store().tree(space).unwrap();
    assert!(tree.other.is_empty());
    tree.rows.iter().find(|it| it.id == id).unwrap().parent
}

#[test]
fn starts_and_shows() {
    let mut page = page(&["old"]);
    let plan = page.id;
    let id = start(&mut page, MakeAs::Page, Some(plan));
    assert_eq!(parent_in_tree(&mut page, id), Some(plan));
    assert_eq!(page.store().can_edit(id).unwrap(), Ok(()));
    // The empty text stays while an editor is open and closes.
    write(&mut page, id, "", doc(&[""]));
    assert_eq!(page.store().layers(id).unwrap().len(), 1);

    write(&mut page, id, "Roof ", doc(&["words"]));
    let space = page.it.space;
    let tree = page.store().tree(space).unwrap();
    let node = tree.rows.iter().find(|it| it.id == id).unwrap();
    assert_eq!((&*node.title, node.status), ("Roof", Life::Draft));
    assert_eq!(page.store().drafts().unwrap()[0].title, "Roof ");
    // Nothing goes out by itself.
    page.finish();
    assert_eq!(page.states(), []);
    assert!(page.store().content(id).unwrap().is_some());

    // Without a parent it is below the overview, and a blog post is nowhere.
    let home = page.store().space(space).unwrap().unwrap().home;
    let id = start(&mut page, MakeAs::LiveDoc, None);
    let row = page.store().content(id).unwrap().unwrap();
    assert_eq!((row.parent, row.live), (home, true));
    let id = start(&mut page, MakeAs::BlogPost, Some(plan));
    let row = page.store().content(id).unwrap().unwrap();
    assert_eq!((row.parent, row.kind), (None, Kind::Blog));
}

#[test]
fn empty_draft_disappears() {
    let mut page = page(&["old"]);
    let id = start(&mut page, MakeAs::Page, None);
    write(&mut page, id, " ", doc(&[""]));
    assert!(page.store().drop_if_empty(id).unwrap());
    assert!(page.store().content(id).unwrap().is_none());
    assert_eq!(page.store().drafts().unwrap(), []);
    assert!(!page.store().drop_if_empty(id).unwrap());

    let rule = json!({"type": "doc", "version": 1, "content": [{"type": "rule"}]});
    for (title, text) in [("T", doc(&[""])), ("", doc(&["words"])), ("", rule)] {
        let id = start(&mut page, MakeAs::Page, None);
        write(&mut page, id, title, text);
        assert!(!page.store().drop_if_empty(id).unwrap(), "{title}");
    }
    // Something is below it, or waits around it.
    let above = start(&mut page, MakeAs::Page, None);
    let below = start(&mut page, MakeAs::Page, Some(above));
    let now = page.now();
    let label = ("label", "red");
    page.store()
        .add_edit(below, label, json!({"to": true}), now)
        .unwrap();
    for id in [above, below] {
        assert!(!page.store().drop_if_empty(id).unwrap());
    }
    // A page that Confluence has isn't for this.
    let plan = page.id;
    assert!(!page.store().drop_if_empty(plan).unwrap());
}

#[test]
fn title_taken() {
    let mut page = page(&["old"]);
    let (plan, space) = (page.id, page.it.space);
    let id = start(&mut page, MakeAs::Page, None);
    let taken = |page: &mut Page, kind, title: &str, except| {
        let found = page.store().title_taken((kind, space), title, except);
        found.unwrap()
    };
    assert_eq!(taken(&mut page, Kind::Page, " PLAN ", id), Some(plan));
    // Both can be there, so this one is free.
    assert_eq!(taken(&mut page, Kind::Page, "Plán", id), None);
    assert_eq!(taken(&mut page, Kind::Page, "Plan", plan), None);
    assert_eq!(taken(&mut page, Kind::Blog, "Plan", id), None);
    assert_eq!(taken(&mut page, Kind::Page, "Plan B", id), None);
    assert_eq!(taken(&mut page, Kind::Page, "", id), None);
    // Two drafts may share one, until the first goes.
    let other = start(&mut page, MakeAs::Page, None);
    write(&mut page, other, "Roof", doc(&["a"]));
    assert_eq!(taken(&mut page, Kind::Page, "roof", id), None);
    create(&mut page, other).unwrap();
    assert_eq!(taken(&mut page, Kind::Page, "roof", id), Some(other));
    // One in the trash is free.
    let now = page.now();
    let agreed = Agreed::default();
    page.store().trash(&[plan], &agreed, now).unwrap().unwrap();
    page.finish();
    assert_eq!(taken(&mut page, Kind::Page, "Plan", id), None);
}

#[test]
fn parent_in_the_trash() {
    let mut page = page(&["old"]);
    let (plan, space) = (page.id, page.it.space);
    let home = page.store().space(space).unwrap().unwrap().home;
    let id = start(&mut page, MakeAs::Page, Some(plan));
    write(&mut page, id, "Roof", doc(&["words"]));
    assert!(!page.store().draft_place(id).unwrap().unwrap().is_lost);
    let (now, agreed) = (page.now(), Agreed::default());
    page.store().trash(&[plan], &agreed, now).unwrap().unwrap();
    // On its way to the trash, and there.
    for _ in 0..2 {
        let place = page.store().draft_place(id).unwrap().unwrap();
        assert_eq!((place.spot.parent, place.is_lost), (home, true));
        assert_eq!(parent_in_tree(&mut page, id), home);
        page.finish();
    }
    // A blog post was never going there.
    page.store()
        .draft_becomes(id, MakeAs::BlogPost)
        .unwrap()
        .unwrap();
    assert!(!page.store().draft_place(id).unwrap().unwrap().is_lost);
    let lists = page.store().home("", &HashSet::new(), now).unwrap();
    assert_eq!(
        (&lists.drafted[&id].above, lists.drafted[&id].is_lost),
        (&None, false)
    );
    page.store()
        .draft_becomes(id, MakeAs::Page)
        .unwrap()
        .unwrap();
    create(&mut page, id).unwrap();
    page.finish();
    assert_eq!(page.states(), []);
    page.id = page.store().real_id(id).unwrap();
    assert_eq!(page.on_site()["parentId"], home.unwrap().to_string());
}

#[test]
fn offline_new_page_with_child() {
    let mut page = page(&["old"]);
    let above = start(&mut page, MakeAs::Page, None);
    let below = start(&mut page, MakeAs::Page, Some(above));
    write(&mut page, above, "Above", doc(&["a"]));
    write(&mut page, below, "Below", doc(&["b"]));
    let (mut open, _) = Writing::open(page.store(), above).unwrap().unwrap();
    create(&mut page, above).unwrap();
    create(&mut page, below).unwrap();
    page.it.wiki.trouble(Trouble::LoseBefore);
    let _ = page.it.syncer.send_edits();
    assert!(!page.states().is_empty());
    page.finish();
    assert_eq!(page.states(), []);
    let ids = [above, below].map(|it| page.store().real_id(it).unwrap());
    assert!(ids.iter().all(|it| !is_new(*it)));
    page.id = ids[1];
    assert_eq!(page.on_site()["parentId"], ids[0].to_string());
    assert_eq!(page.site(), ["b"]);
    // An editor that was open all the time goes on with the page that Confluence made.
    let now = page.now();
    let more = Text {
        title: "Above".into(),
        doc: doc(&["a and more"]),
        version: None,
    };
    open.store(page.store(), &more, now).unwrap();
    let layers = page.store().layers(ids[0]).unwrap();
    assert!(layers.last().unwrap().text.doc == more.doc);
}

#[test]
fn becomes_something_else() {
    let mut page = page(&["old"]);
    let above = start(&mut page, MakeAs::Page, None);
    write(&mut page, above, "Above", doc(&["a"]));
    let below = start(&mut page, MakeAs::Page, Some(above));
    let (now, blog) = (page.now(), spot(&page, MakeAs::BlogPost, None));
    let done = page.store().create(above, &blog, "", now).unwrap();
    assert_eq!(done, Err(NotNow::HasBelow));
    let done = page.store().draft_becomes(above, MakeAs::BlogPost);
    assert_eq!(done.unwrap(), Err(NotNow::HasBelow));
    assert!(page.store().drop_if_empty(below).unwrap());
    let becomes = |page: &mut Page, make| page.store().draft_becomes(above, make).unwrap();
    becomes(&mut page, MakeAs::BlogPost).unwrap();
    becomes(&mut page, MakeAs::LiveDoc).unwrap();
    let place = page.store().draft_place(above).unwrap().unwrap();
    assert_eq!(place.spot, spot(&page, MakeAs::LiveDoc, place.spot.parent));
    assert!(place.spot.parent.is_some());
    let plan = page.id;
    let under = start(&mut page, MakeAs::Page, Some(plan));
    for (make, above) in [(MakeAs::Page, Some("Plan")), (MakeAs::BlogPost, None)] {
        page.store().draft_becomes(under, make).unwrap().unwrap();
        let lists = page.store().home("", &HashSet::new(), now).unwrap();
        assert_eq!(lists.drafted[&under].above.as_deref(), above);
    }
    let done = page.store().create(above, &blog, "", now).unwrap();
    done.unwrap();
    assert_eq!(becomes(&mut page, MakeAs::Page), Err(NotNow::OnItsWay));
    assert!(page.store().draft_place(above).unwrap().is_none());
    page.finish();
    let id = page.store().real_id(above).unwrap();
    let row = page.store().content(id).unwrap().unwrap();
    assert_eq!((row.kind, row.status), (Kind::Blog, Life::Current));
}

#[test]
fn live_doc_that_waits() {
    let mut page = page(&["old"]);
    let id = start(&mut page, MakeAs::LiveDoc, None);
    write(&mut page, id, "", doc(&["a"]));
    assert_eq!(create(&mut page, id), Err(NotNow::NoTitle));
    write(&mut page, id, "Live", doc(&["a"]));
    let edit = create(&mut page, id).unwrap();
    // Someone can go on typing while it goes.
    assert_eq!(page.store().can_edit(id).unwrap(), Ok(()));
    page.store().back_to_draft(edit).unwrap().unwrap();
    assert_eq!(page.store().can_edit(id).unwrap(), Ok(()));
}

#[test]
fn thrown_away_and_back() {
    let mut page = page(&["old"]);
    let plan = page.id;
    let id = start(&mut page, MakeAs::Page, Some(plan));
    let below = start(&mut page, MakeAs::Page, Some(id));
    write(&mut page, id, "Roof", doc(&["words"]));
    let now = page.now();
    let label = ("label", "red");
    page.store()
        .add_edit(id, label, json!({"to": true}), now)
        .unwrap();
    // A file of another page that moves here.
    let moves = ("change file", "att1");
    page.store()
        .add_edit(plan, moves, json!({"page": id}), now)
        .unwrap();
    // Also one that waits to be published. "Undo" may not publish it.
    create(&mut page, id).unwrap();
    let before = page.store().content(id).unwrap();
    let thrown = page.store().throw_draft(id, now).unwrap().ok().unwrap();
    assert!(page.store().content(id).unwrap().is_none());
    assert_eq!(page.states(), []);
    assert_eq!(parent_in_tree(&mut page, below), Some(plan));

    page.store().bring_back(thrown, now).unwrap();
    assert!(page.store().content(id).unwrap() == before);
    let edits = page.store().edits().unwrap();
    let about: Vec<_> = edits.iter().map(|it| (&*it.step, it.content)).collect();
    assert_eq!(about, [("label", id), ("change file", plan)]);
    page.store().drop_edit(edits[1].id).unwrap().unwrap();
    assert_eq!(page.states(), [WikiState::Waiting]);
    assert_eq!(parent_in_tree(&mut page, below), Some(id));
    let layers = page.store().layers(id).unwrap();
    assert_eq!(layers.len(), 1);
    assert_eq!(layers[0].kind, LayerKind::Draft);
    page.finish();
    assert!(is_new(page.store().real_id(id).unwrap()));

    // It can still be published.
    create(&mut page, id).unwrap();
    page.finish();
    assert_eq!(page.states(), []);
    // From here on it is in Confluence.
    let gone = page.store().throw_draft(id, now).unwrap();
    assert_eq!(gone.err(), Some(NotNow::Nothing));
}

/// What it was below got its real id before "Undo".
#[test]
fn back_below_what_was_made() {
    let mut page = page(&["old"]);
    let above = start(&mut page, MakeAs::Page, None);
    write(&mut page, above, "Above", doc(&["a"]));
    let id = start(&mut page, MakeAs::Page, Some(above));
    write(&mut page, id, "Roof", doc(&["b"]));
    let below = start(&mut page, MakeAs::Page, Some(id));
    create(&mut page, above).unwrap();
    let now = page.now();
    let thrown = page.store().throw_draft(id, now).unwrap().ok().unwrap();
    page.finish();
    let made = page.store().real_id(above).unwrap();
    assert!(!is_new(made));
    page.store().bring_back(thrown, now).unwrap();
    let place = page.store().draft_place(id).unwrap().unwrap();
    assert_eq!((place.spot.parent, place.is_lost), (Some(made), false));
    assert_eq!(parent_in_tree(&mut page, below), Some(id));
}

/// One that Confluence refused is a draft again, so its title is free and can change.
#[test]
fn title_of_a_refused_one() {
    let mut page = page(&["old"]);
    let space = page.it.space;
    let id = start(&mut page, MakeAs::Page, None);
    write(&mut page, id, "Roof", doc(&["a"]));
    create(&mut page, id).unwrap();
    let edits = page.store().edits().unwrap();
    let edit = edits.iter().find(|it| it.step == CREATE).unwrap();
    let refused = WikiState::Refused(Why::NotAllowed);
    page.store().stop_edit(edit.id, &refused).unwrap();
    let taken = page.store().title_taken((Kind::Page, space), "Roof", 0);
    assert_eq!(taken.unwrap(), None);
    write(&mut page, id, "Roof 2", doc(&["a"]));
    let row = page.store().content(id).unwrap().unwrap();
    assert_eq!(row.title, "Roof 2");
}

#[test]
fn started_with_this_title() {
    let mut page = page(&["old"]);
    let space = page.it.space;
    let id = start(&mut page, MakeAs::Page, None);
    write(&mut page, id, "Roof plan", doc(&["a"]));
    let found = |page: &mut Page, title| page.store().started(space, title).unwrap();
    assert_eq!(found(&mut page, "roof PLAN"), Some(id));
    assert_eq!(found(&mut page, "Roof"), None);
    // Also while it waits to go.
    create(&mut page, id).unwrap();
    assert_eq!(found(&mut page, "Roof plan"), Some(id));
    page.finish();
    assert_eq!(found(&mut page, "Roof plan"), None);
}

#[test]
fn right_missing() {
    let mut page = page(&["old"]);
    let space = page.it.space;
    let mut space = page.store().space(space).unwrap().unwrap();
    for (words, page, blog) in [
        (None, true, true),
        (Some(vec!["read"]), false, false),
        (Some(vec!["read", "create page"]), true, false),
        (Some(vec!["create blogpost"]), false, true),
    ] {
        space.operations = words.map(|it| it.into_iter().map(String::from).collect());
        assert_eq!(space.may_make(Kind::Page), page);
        assert_eq!(space.may_make(Kind::Folder), page);
        assert_eq!(space.may_make(Kind::Blog), blog);
    }
    (space.operations, space.archived) = (None, true);
    assert!(!space.may_make(Kind::Page));

    let id = page.id;
    let mut row = page.store().content(id).unwrap().unwrap();
    row.operations = Some(vec!["update".into()]);
    assert!(!row.may_make_below());
    row.operations = Some(vec!["create page".into()]);
    assert!(row.may_make_below());
    // As Confluence says it about a page that someone opened.
    let said = json!({"operations": {"results": [{"operation": "create", "targetType": "page"}]}});
    row.operations = operations_in(&said, "page");
    assert!(row.may_make_below());
    let said =
        json!({"operations": {"results": [{"operation": "create", "targetType": "comment"}]}});
    row.operations = operations_in(&said, "page");
    assert!(!row.may_make_below());
    row.operations = None;
    row.status = Life::Archived;
    assert!(!row.may_make_below());
}

#[test]
fn left_behind() {
    let mut page = page(&["old"]);
    let now = page.now();
    let leave = |page: &mut Page, id: u64| page.store().leave_draft(id, now).unwrap();
    let id = start(&mut page, MakeAs::Page, None);
    assert_eq!(leave(&mut page, id), Left::Dropped);
    assert_eq!(leave(&mut page, id), Left::Stays, "it is gone already");
    let id = start(&mut page, MakeAs::Page, None);
    write(&mut page, id, "Roof", doc(&["words"]));
    assert_eq!(leave(&mut page, id), Left::Stays);
    assert_eq!(page.states(), []);

    let live = start(&mut page, MakeAs::LiveDoc, None);
    write(&mut page, live, " ", doc(&["words"]));
    assert!(matches!(leave(&mut page, live), Left::Waits(why) if why.contains("title")));
    let taken = page.title();
    write(&mut page, live, &taken, doc(&["words"]));
    assert!(matches!(leave(&mut page, live), Left::Waits(why) if why.contains("already")));
    assert_eq!(page.states(), []);
    write(&mut page, live, "Live", doc(&["words"]));
    assert_eq!(leave(&mut page, live), Left::Made);
    assert_eq!(leave(&mut page, live), Left::Stays, "it is on its way");
    page.finish();
    assert!(!is_new(page.store().real_id(live).unwrap()));
}

#[test]
fn why_it_cant_go_there() {
    let mut page = page(&["old"]);
    let (plan, taken) = (page.id, page.title());
    let above = start(&mut page, MakeAs::Page, None);
    write(&mut page, above, "Above", doc(&["a"]));
    let id = start(&mut page, MakeAs::Page, Some(above));
    let why = |page: &mut Page, title: &str, make, parent| {
        let spot = spot(page, make, parent);
        page.store().why_not_there(id, title, &spot).unwrap()
    };
    assert_eq!(why(&mut page, "Roof", MakeAs::Page, Some(plan)), None);
    assert!(why(&mut page, " ", MakeAs::Page, None).is_some());
    assert!(why(&mut page, &"a".repeat(256), MakeAs::Page, None).is_some());
    let said = why(&mut page, "Roof", MakeAs::Page, Some(above)).unwrap();
    assert!(said.starts_with("Publish Above first"), "{said}");
    let said = why(&mut page, &taken.to_uppercase(), MakeAs::LiveDoc, None).unwrap();
    assert!(said.contains("already"), "{said}");
    // Of another kind it is free.
    let space = page.it.space;
    let mut space = page.store().space(space).unwrap().unwrap();
    space.operations = Some(vec!["create blogpost".into()]);
    page.store().put_spaces(&[space]).unwrap();
    assert_eq!(why(&mut page, &taken, MakeAs::BlogPost, None), None);
}
