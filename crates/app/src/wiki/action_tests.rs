//! What someone can do with a page besides editing it. There is no sync here: what Confluence says is
//! made up, and what goes over the line is tested with the edits, in the core.

use std::sync::{Arc, Mutex};

use gpui_kit::{
    AppContext, TestAppContext,
    component::WindowExt,
    test::{TestEventExt, TestWindowExt},
};
use jirst_core::adf::Width;
use jirst_core::wiki::{
    Access, Allowed, Asked, Content, Extras, Kind, Limits, Of, PageStatus, Principal, Restrictions,
    Task, Text, Watched, WikiEvent,
    calls::{
        classification::Level,
        people::{Account, FORMER},
        space_people::SpacePeople,
        spaces::Theme,
        states::Choices,
    },
    edits::{Audience, Weighing, Why, WikiEdit, WikiState},
    find::Search,
};

use super::{
    actions::AskAround,
    details::{Asks, FromSite},
    links::How,
    page::Where,
    page_tests::{
        click_id, content, go, heading, main, on_page, open, says, settle, text, version, wiki,
        with,
    },
    screens::WikiScreen,
};
use crate::{
    board::tests::{click_in_menu, click_label, has_label, is_on_screen, press, type_text},
    screens::Screen,
    testing::TestApp,
};

const ME: &str = "70121:sam";

/// What Confluence would say.
#[derive(Default)]
pub(super) struct Made {
    pub watchers: Vec<String>,
    pub restrictions: Restrictions,
    pub level: Option<Level>,
    pub asked: Mutex<Vec<String>>,
    /// Who can see something after any change in the tree.
    pub audience: Mutex<Vec<Audience>>,
    /// Without it there is no connection.
    pub trash: Mutex<Option<Vec<Content>>>,
    /// Without it there is no connection.
    pub people: Mutex<Option<SpacePeople>>,
    pub themes: Vec<Theme>,
    /// Without it there is no connection.
    pub tasks: Mutex<Option<Vec<Task>>>,
    /// Without it there is no connection.
    pub found: Mutex<Option<Vec<u64>>>,
    pub left: Vec<String>,
}

fn status(name: &str) -> PageStatus {
    PageStatus {
        name: name.into(),
        colour: "#ffc400".into(),
    }
}

fn level(id: &str) -> Level {
    Level {
        id: id.into(),
        name: format!("Level {id}"),
        description: String::new(),
        guideline: String::new(),
        colour: "RED".into(),
    }
}

impl AskAround for Made {
    fn watches(&self, _: u64) -> Result<bool, Asked> {
        Ok(self.watchers.contains(&ME.to_string()))
    }

    fn watches_space(&self, _: &str) -> Result<bool, Asked> {
        Ok(false)
    }

    fn watchers(&self, _: u64) -> Result<Vec<String>, Asked> {
        Ok(self.watchers.clone())
    }

    fn watchers_of_space(&self, _: &str) -> Result<Vec<String>, Asked> {
        Err(Asked::NotAllowed)
    }

    fn states(&self, content: u64) -> Result<Choices, Asked> {
        self.asked.lock().unwrap().push(format!("states {content}"));
        Ok(Choices {
            suggested: vec![status("Ruw concept"), status("Klaar")],
            own: vec![status("Bijna")],
        })
    }

    fn restrictions(&self, _: Kind, _: u64) -> Result<Restrictions, Asked> {
        Ok(self.restrictions.clone())
    }

    fn levels(&self) -> Result<Vec<Level>, Asked> {
        Ok(vec![level("1"), level("2")])
    }

    fn level(&self, _: Kind, _: u64) -> Result<Level, Asked> {
        self.level.clone().ok_or(Asked::Gone)
    }

    fn accounts(&self, all: &[String]) -> Result<Vec<Account>, Asked> {
        // Confluence leaves out Sam.
        let account = |id: &String| Account {
            id: id.clone(),
            name: if id == "sam" { FORMER } else { "Named" }.into(),
            is_app: false,
            is_missing: id == "sam",
        };
        Ok(all.iter().map(account).collect())
    }

    fn group(&self, id: &str) -> Result<String, Asked> {
        Ok(format!("Group {id}"))
    }

    fn audience(&self, _: &Weighing) -> Result<Vec<Audience>, Asked> {
        Ok(self.audience.lock().unwrap().clone())
    }

    fn tasks(&self, _: &Of) -> Result<Vec<Task>, Asked> {
        self.tasks.lock().unwrap().clone().ok_or(Asked::Offline)
    }

    fn trash(&self, _: u64) -> Result<Vec<Content>, Asked> {
        self.trash.lock().unwrap().clone().ok_or(Asked::Offline)
    }

    fn space_people(&self, _: u64) -> Result<SpacePeople, Asked> {
        self.people.lock().unwrap().clone().ok_or(Asked::Offline)
    }

    fn space_level(&self, _: u64) -> Result<Level, Asked> {
        self.level.clone().ok_or(Asked::Gone)
    }

    fn themes(&self) -> Result<Vec<Theme>, Asked> {
        Ok(self.themes.clone())
    }

    fn theme(&self, _: &str) -> Result<Option<String>, Asked> {
        Ok(None)
    }

    fn found(&self, search: &Search) -> Result<(Vec<u64>, bool), Asked> {
        self.asked.lock().unwrap().push(search.cql());
        let found = self.found.lock().unwrap().clone();
        Ok((found.ok_or(Asked::Offline)?, true))
    }

    fn left(&self, all: &[String]) -> Result<Vec<String>, Asked> {
        let left = all.iter().filter(|it| self.left.contains(it));
        Ok(left.cloned().collect())
    }

    fn views(&self, content: u64) -> Result<u64, Asked> {
        self.asked.lock().unwrap().push(format!("views {content}"));
        Ok(content)
    }
}

/// Page 2 with everything known about it, and on the screen.
fn start(cx: &mut TestAppContext, made: Made) -> (TestApp<'_>, Arc<Made>) {
    let mut app = open(cx);
    let made = Arc::new(made);
    let around = made.clone();
    with(&mut app, move |shell, _, _| {
        shell.wiki.around = Some(around);
    });
    put(&mut app, |_| {});
    go(&mut app, 2);
    (app, made)
}

fn put(app: &mut TestApp, change: impl FnOnce(&mut Content)) {
    wiki(app, |store| {
        let mut page = Content {
            extras: Some(Extras {
                wide: Some(false),
                ..Extras::default()
            }),
            limits: Some(Limits::default()),
            ..content(2, "Long page")
        };
        change(&mut page);
        store.put_content(&[page]).unwrap();
    });
}

fn choose(app: &mut TestApp, action: &str) {
    click_id(app, "page-actions");
    click_in_menu(app, action);
    settle(app);
}

fn edits(app: &mut TestApp) -> Vec<WikiEdit> {
    app.wait(std::time::Duration::from_millis(300));
    settle(app);
    wiki(app, |store| store.edits().unwrap())
}

/// What a line says that a screen reader hears when it changes.
fn hears(app: &mut TestApp, id: &'static str, words: &str) -> bool {
    app.window(|window, _| {
        let line = window.find_all(id).pop();
        line.and_then(|it| it.label().map(|it| it == words)) == Some(true)
    })
}

fn steps(app: &mut TestApp) -> Vec<String> {
    edits(app).into_iter().map(|it| it.step).collect()
}

fn page(app: &mut TestApp) -> Content {
    settle(app);
    wiki(app, |store| store.content(2).unwrap().unwrap())
}

fn refuse(app: &mut TestApp, why: Why) {
    wiki(app, |store| {
        let refused = WikiState::Refused(why);
        store.stand_in_answer(2, &refused, None).unwrap();
    });
    says(app, WikiEvent::Edits);
}

#[gpui_kit::test]
fn status_in_another_language(cx: &mut TestAppContext) {
    let (mut app, made) = start(cx, Made::default());
    choose(&mut app, "Page status…");
    assert_eq!(*made.asked.lock().unwrap(), ["states 2"]);
    // As the space has them, and your own.
    for name in ["Ruw concept", "Klaar", "Bijna"] {
        assert!(has_label(&mut app, name), "{name}");
    }
    type_text(&mut app, "klaar");
    // It is there already, so nothing new.
    assert!(!has_label(&mut app, "klaar, New, Green"));
    press(&mut app, "enter");
    assert_eq!(steps(&mut app), ["status"]);
    let now = page(&mut app).extras.unwrap().status;
    assert!(now == Some(status("Klaar")));
    assert!(has_label(&mut app, "Status Klaar"));

    // A new one, from its mark below the title.
    click_id(&mut app, "change-status");
    type_text(&mut app, "Vraag het aan Kim, bitte");
    assert!(hears(
        &mut app,
        "pick-note",
        "A status has at most 20 letters"
    ));
    press(&mut app, "secondary-a");
    type_text(&mut app, "Vraag het aan Kim");
    click_label(&mut app, "Vraag het aan Kim, New, Red");
    settle(&mut app);
    let now = page(&mut app).extras.unwrap().status.unwrap();
    assert_eq!(now.name, "Vraag het aan Kim");
    assert_eq!(now.colour, "#ff7452");
    // Back to the one before it. The message about that one fades first.
    app.wait(std::time::Duration::from_secs(1));
    assert_eq!(super::page_tests::count(&mut app, "undo-around"), 1);
    click_id(&mut app, "undo-around");
    let now = page(&mut app).extras.unwrap().status;
    assert_eq!(now.map(|it| it.name).as_deref(), Some("Klaar"));
}

#[gpui_kit::test]
fn labels(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    choose(&mut app, "Labels…");
    type_text(&mut app, "Old Rates");
    press(&mut app, "enter");
    settle(&mut app);
    // As Confluence writes it, and the list stays open.
    assert_eq!(page(&mut app).extras.unwrap().labels, ["old-rates"]);
    assert!(has_label(&mut app, "old-rates, chosen"));
    press(&mut app, "enter");
    assert_eq!(steps(&mut app), Vec::<String>::new());
    assert!(page(&mut app).extras.unwrap().labels.is_empty());
}

fn only(people: &[&str]) -> Limits {
    let mut limits = Limits::default();
    limits.view.people = people.iter().map(|it| it.to_string()).collect();
    limits
}

#[gpui_kit::test]
fn restricted_parent(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    put(&mut app, |page| page.limits = Some(only(&[ME])));
    wiki(&mut app, |store| {
        let below = Content {
            parent: Some(2),
            limits: Some(Limits::default()),
            ..content(4, "Below it")
        };
        store.put_content(&[below]).unwrap();
    });
    go(&mut app, 4);
    // It says which one.
    let lock = "Restrictions. Limited by “Long page”: only some people can see that and what is \
                below it";
    assert!(has_label(&mut app, lock));
    click_id(&mut app, "page-lock");
    let above = "Only people who can see “Long page” can see this, because it is in there.";
    assert!(has_label(&mut app, above));
    assert!(!is_on_screen(&mut app, "allowed-list"));
    click_id(&mut app, "nothing");
    // This person is on it from the start.
    assert!(has_label(&mut app, "You, Can edit"));
    type_text_in_list(&mut app, "Kim");
    assert!(has_label(&mut app, "Kim, Can edit"));
    assert!(has_label(&mut app, "Kim, chosen"));
    let warning = "Not on the list of “Long page”, so they can't see this either: Kim.";
    assert!(hears(&mut app, "restrictions-warning", warning));
    click_id(&mut app, "save-restrictions");
    let all = edits(&mut app);
    assert_eq!(
        (all.len(), &*all[0].step, all[0].content),
        (1, "restrict", 4)
    );
    let now = wiki(&mut app, |store| {
        store.restrictions_now(4, Restrictions::default()).unwrap()
    });
    assert!(now.access == Access::Nothing && now.all.len() == 2);
    assert!(has_label(
        &mut app,
        "Restrictions. Only some people can see this"
    ));
}

fn type_text_in_list(app: &mut TestApp, name: &str) {
    app.window(|window, cx| {
        let list = window
            .within("pick")
            .find_by_label("Search people and groups");
        let at = list.bounds().center();
        window.pointer_down(at, gpui_kit::MouseButton::Left, cx);
        window.pointer_up(at, gpui_kit::MouseButton::Left, cx);
    });
    type_text(app, name);
    press(app, "enter");
    settle(app);
}

/// The answer can take a while. Nothing changes or closes before that, so it always gets said.
#[gpui_kit::test]
fn restricting_slowly(cx: &mut TestAppContext) {
    let made = Made {
        restrictions: Restrictions {
            access: Access::Nothing,
            all: vec![Allowed {
                who: Principal::Person(ME.into()),
                may_edit: true,
            }],
        },
        ..Made::default()
    };
    let (mut app, _) = start(cx, made);
    choose(&mut app, "Restrictions…");
    click_id(&mut app, ("disallow", 0_usize));
    let (go_on, before) = async_channel::bounded::<()>(1);
    with(&mut app, |shell, _, cx| {
        shell.wiki.changing = Some(cx.background_spawn(async move {
            let _ = before.recv().await;
        }));
    });
    click_id(&mut app, "save-restrictions");
    settle(&mut app);
    click_id(&mut app, "everyone");
    click_id(&mut app, "cancel-restrictions");
    press(&mut app, "escape");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "allowed-list"));
    go_on.try_send(()).unwrap();
    app.wait(std::time::Duration::from_millis(300));
    settle(&mut app);
    click_label(&mut app, "Save anyway");
    assert_eq!(edits(&mut app)[0].data["locks_out"], true);
    assert!(!is_on_screen(&mut app, "allowed-list"));
}

/// Who takes themselves off is asked first, and "Undo" gives everything back.
#[gpui_kit::test]
fn locks_you_out(cx: &mut TestAppContext) {
    let both = [ME, "kim"].map(|it| Allowed {
        who: Principal::Person(it.into()),
        may_edit: true,
    });
    let made = Made {
        restrictions: Restrictions {
            access: Access::Nothing,
            all: both.to_vec(),
        },
        ..Made::default()
    };
    let before = made.restrictions.clone();
    let (mut app, _) = start(cx, made);
    choose(&mut app, "Restrictions…");
    assert!(has_label(&mut app, "Named, Can edit"));
    click_id(&mut app, ("disallow", 0_usize));
    click_id(&mut app, "save-restrictions");
    settle(&mut app);
    assert!(edits(&mut app).is_empty());
    // "Cancel" gives the list back as it was made.
    press(&mut app, "escape");
    settle(&mut app);
    assert!(is_on_screen(&mut app, "allowed-list"));
    click_id(&mut app, "save-restrictions");
    settle(&mut app);
    click_label(&mut app, "Save anyway");
    let all = edits(&mut app);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].data["locks_out"], true);
    assert!(!is_on_screen(&mut app, "allowed-list"));
    app.wait(std::time::Duration::from_secs(1));
    click_id(&mut app, "undo-around");
    edits(&mut app);
    // With what Confluence has, that is the list as it was, in another order.
    let mut now = wiki(&mut app, |store| {
        store.restrictions_now(2, before.clone()).unwrap()
    });
    now.all.reverse();
    assert!(now == before);

    app.wait(std::time::Duration::from_secs(11));
    choose(&mut app, "Restrictions…");
    click_id(&mut app, ("disallow", 1_usize));
    click_id(&mut app, "save-restrictions");
    settle(&mut app);
    click_label(&mut app, "Save anyway");
    settle(&mut app);
    refuse(&mut app, Why::CantRestrict);
    let said = "The change of who can see and edit this didn't arrive: ";
    assert!(has_label(&mut app, &format!("{said}{}", Why::CantRestrict)));
    // The page isn't more open or closed than Confluence has it, and trying again works.
    click_label(
        &mut app,
        "Try again: The change of who can see and edit this",
    );
    assert!(edits(&mut app)[0].state == WikiState::Waiting);
}

#[gpui_kit::test]
fn mail_program_gets_no_text(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    choose(&mut app, "Share by email");
    let url = app.cx.opened_url().unwrap();
    let mail = url::Url::parse(&url).unwrap();
    assert_eq!((mail.scheme(), mail.path()), ("mailto", ""));
    let parts: Vec<_> = mail.query_pairs().into_owned().collect();
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0], ("subject".into(), "Long page".into()));
    let address = on_page(&mut app, |page, _| page.url().unwrap());
    // The title, the link, and nothing that is on the page.
    assert_eq!(parts[1].1, format!("Long page\r\n{address}"));
}

#[gpui_kit::test]
fn link_to_this_heading(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    wiki(&mut app, |store| {
        let words = [vec![heading("First part")], super::page_tests::long(80)].concat();
        store.put_text(2, &text("Long page", words, 2)).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    settle(&mut app);
    super::page_tests::scroll_to(&mut app, 10);
    settle(&mut app);
    choose(&mut app, "Copy link to this heading");
    let copied = app.cx.read_from_clipboard().and_then(|it| it.text());
    assert!(copied.unwrap().ends_with("#First-part"));
}

/// Going away would lose what is in the dialog, so the card is all there is.
#[gpui_kit::test]
fn name_in_a_dialog(cx: &mut TestAppContext) {
    let made = Made {
        watchers: vec!["sam".into()],
        ..Made::default()
    };
    let (mut app, _) = start(cx, made);
    press(&mut app, "w");
    settle(&mut app);
    // The copy has the name of an account that Confluence leaves out.
    assert!(has_label(&mut app, "Sam"));
    app.window(|window, cx| window.hover("watcher-name", cx));
    app.wait(std::time::Duration::from_secs(1));
    assert!(is_on_screen(&mut app, "person-card"));
    assert!(!is_on_screen(&mut app, "open-profile"));
    click_id(&mut app, "watcher-name");
    assert!(is_on_screen(&mut app, "watch"));
    assert_eq!(super::page_tests::main(&mut app), Some(2));
}

#[gpui_kit::test]
fn watch_and_below(cx: &mut TestAppContext) {
    let made = Made {
        watchers: vec!["kim".into()],
        ..Made::default()
    };
    let (mut app, _) = start(cx, made);
    press(&mut app, "w");
    settle(&mut app);
    // Confluence has no way to watch what is below a page, so nobody should expect it.
    let about = "You get news about this page and its comments, and not about what is below it.";
    assert!(hears(&mut app, "watch-note", about));
    assert!(has_label(&mut app, "Named"));
    click_id(&mut app, "watch");
    assert!(has_label(&mut app, "You"));
    let all = edits(&mut app);
    assert_eq!((all.len(), &*all[0].step, all[0].content), (1, "watch", 2));
    // An administrator can take someone else off.
    click_label(&mut app, "Remove Named from who watches");
    assert!(!has_label(&mut app, "Named"));
    assert_eq!(steps(&mut app), ["watch", "watcher"]);
    // The space is something else, and who watches that is a secret here.
    click_id(&mut app, "space");
    assert!(!is_on_screen(&mut app, "watchers"));
    click_id(&mut app, "watch");
    assert_eq!(steps(&mut app), ["watch", "watcher", "watch space"]);
    let on = wiki(&mut app, |store| store.watching(&Watched::Space(7)));
    assert_eq!(on.unwrap(), Some(true));
}

/// The smallest picture there is.
const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0, 0, 0, 0x0d, b'I', b'H', b'D', b'R', 0, 0, 0,
    1, 0, 0, 0, 1, 8, 6, 0, 0, 0, 0x1f, 0x15, 0xc4, 0x89, 0, 0, 0, 0x0d, b'I', b'D', b'A', b'T',
    0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0xf0, 0x1f, 0, 5, 0, 1, 0xff, 0x89, 0x99, 0x3d, 0x1d, 0, 0,
    0, 0, b'I', b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
];

#[gpui_kit::test]
fn cover_upload_fails(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    let folder = tempfile::tempdir().unwrap();
    let (words, picture) = (folder.path().join("a.txt"), folder.path().join("top.png"));
    std::fs::write(&words, "words").unwrap();
    std::fs::write(&picture, PNG).unwrap();
    choose(&mut app, "Header picture…");
    click_id(&mut app, "choose-picture");
    app.cx.simulate_path_prompt_response(|_| Some(vec![words]));
    settle(&mut app);
    let wrong = "This isn't a picture. Choose a PNG, JPEG, GIF or WebP file";
    assert!(hears(&mut app, "picture-problem", wrong));
    click_id(&mut app, "choose-picture");
    app.cx
        .simulate_path_prompt_response(|_| Some(vec![picture]));
    settle(&mut app);
    assert!(is_on_screen(&mut app, "move-picture"));
    // With the keyboard too.
    app.window(|window, cx| window.click("move-picture", cx));
    press(&mut app, "down");
    click_id(&mut app, "apply-picture");
    // It shows before Confluence has it.
    assert_eq!(steps(&mut app), ["file", "cover"]);
    assert!(is_on_screen(&mut app, "header-picture"));
    assert_eq!(page(&mut app).extras.unwrap().cover.unwrap().position, 55.);

    refuse(&mut app, Why::Said("Too large".into()));
    let said = "The new header picture didn't arrive: Too large";
    assert!(has_label(&mut app, said));
    click_label(&mut app, "Undo: The new header picture");
    assert!(edits(&mut app).is_empty());
    assert!(!is_on_screen(&mut app, "header-picture"));
    assert!(!has_label(&mut app, said));
}

#[gpui_kit::test]
fn emoji_in_the_tree(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    let in_tree = |app: &mut TestApp| {
        with(app, |shell, _, cx| {
            let tree = shell.wiki.tree.clone().unwrap();
            tree.read(cx).emoji_of(2)
        })
    };
    assert_eq!(in_tree(&mut app), None);
    choose(&mut app, "Emoji in the title…");
    type_text(&mut app, "rocket");
    press(&mut app, "enter");
    settle(&mut app);
    assert_eq!(in_tree(&mut app).as_deref(), Some("1f680"));
    assert!(on_page(&mut app, |page, _| {
        let extras = page.about.as_ref().unwrap().content.extras.clone();
        extras.unwrap().emoji.as_deref() == Some("1f680")
    }));
    choose(&mut app, "Emoji in the title…");
    click_label(&mut app, "No emoji, Takes 🚀 away");
    settle(&mut app);
    assert_eq!(in_tree(&mut app), None);
}

#[gpui_kit::test]
fn wide(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    choose(&mut app, "Text at full width");
    assert_eq!(page(&mut app).extras.unwrap().wide, Some(true));
    // The text doesn't get narrower when someone edits it.
    press(&mut app, "e");
    settle(&mut app);
    let width = |app: &mut TestApp| {
        on_page(app, |page, cx| {
            let editor = page.editor.as_ref().unwrap().read(cx);
            editor.text.read(cx).page_width()
        })
    };
    assert_eq!(width(&mut app), Width::Full);
    choose(&mut app, "Text at normal width");
    assert_eq!(width(&mut app), Width::Text);
    assert_eq!(steps(&mut app), Vec::<String>::new());
}

#[gpui_kit::test]
fn owner(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    choose(&mut app, "Change owner…");
    type_text(&mut app, "Sam");
    press(&mut app, "enter");
    settle(&mut app);
    // Nobody can take it back by themselves, so it asks.
    assert!(edits(&mut app).is_empty());
    click_label(&mut app, "Change owner");
    assert_eq!(steps(&mut app), ["owner"]);
    assert_eq!(page(&mut app).owner.as_deref(), Some("sam"));
}

#[gpui_kit::test]
fn classification(cx: &mut TestAppContext) {
    let made = Made {
        level: Some(level("1")),
        ..Made::default()
    };
    let (mut app, _) = start(cx, made);
    choose(&mut app, "Classification…");
    assert!(has_label(&mut app, "Level 1, chosen"));
    click_label(&mut app, "Level 2");
    let all = edits(&mut app);
    assert_eq!(
        (&*all[0].step, &all[0].data["from"]),
        ("classification", &"1".into())
    );
    // The message with "Undo" lies over the buttons for a while.
    app.wait(std::time::Duration::from_secs(11));
    settle(&mut app);
    // What waits is newer than what Confluence says.
    choose(&mut app, "Classification…");
    assert!(has_label(&mut app, "Level 2, chosen"));
}

/// The details show what waits, and what Confluence has once that is gone.
#[gpui_kit::test]
fn classification_in_the_details(cx: &mut TestAppContext) {
    let made = Made {
        level: Some(level("1")),
        ..Made::default()
    };
    let (mut app, _) = start(cx, made);
    let has = Arc::new(Mutex::new("1"));
    let site = has.clone();
    with(&mut app, move |shell, _, _| {
        *shell.wiki.details.asks.borrow_mut() = Some(Asks {
            about: Arc::new(move |_, _| FromSite {
                views: Err(Asked::Gone),
                versions: Err(Asked::Gone),
                level: Ok(level(*site.lock().unwrap())),
            }),
            weeks: Arc::new(|_, _| Ok(Vec::new())),
        });
    });
    click_id(&mut app, "page-details");
    settle(&mut app);
    assert!(has_label(&mut app, "Level 1"));
    choose(&mut app, "Classification…");
    click_label(&mut app, "Level 2");
    settle(&mut app);
    assert!(has_label(&mut app, "Level 2") && !has_label(&mut app, "Level 1"));
    app.wait(std::time::Duration::from_secs(1));
    click_id(&mut app, "undo-around");
    let left = edits(&mut app);
    assert!(
        left.iter().all(|it| it.data["to"] == "1"),
        "{:?}",
        left[0].data
    );
    assert!(has_label(&mut app, "Level 1") && !has_label(&mut app, "Level 2"));

    app.wait(std::time::Duration::from_secs(11));
    choose(&mut app, "Classification…");
    click_label(&mut app, "The level of the space");
    settle(&mut app);
    assert!(has_label(&mut app, "The level of the space"));
    refuse(&mut app, Why::NotAllowed);
    settle(&mut app);
    assert!(has_label(&mut app, "Level 1"));

    // It arrives while an older question has no answer yet.
    choose(&mut app, "Classification…");
    click_label(&mut app, "Level 2");
    let all = edits(&mut app);
    on_page(&mut app, |page, cx| page.hold_question(cx));
    *has.lock().unwrap() = "3";
    wiki(&mut app, |store| {
        for it in &all {
            store.drop_edit(it.id).unwrap().unwrap();
        }
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    settle(&mut app);
    assert!(has_label(&mut app, "Level 3"));
}

/// Confluence can refuse it when the page is closed, or behind an editor.
#[gpui_kit::test]
fn refused_behind_your_back(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    let said = format!("The new page status didn't arrive: {}", Why::NotAllowed);
    go(&mut app, 3);
    wiki(&mut app, |store| {
        let now = chrono::Utc::now();
        let _ = store
            .set_status(2, Some(&status("Klaar")), now)
            .unwrap()
            .unwrap();
    });
    refuse(&mut app, Why::NotAllowed);
    settle(&mut app);
    let told = |app: &mut TestApp| {
        app.window(|window, _| {
            let all = window.find_all("open-refused");
            all.len()
        })
    };
    assert_eq!(told(&mut app), 1);
    // Once, whatever else sync says.
    says(&mut app, WikiEvent::Edits);
    settle(&mut app);
    assert_eq!(told(&mut app), 1);
    click_id(&mut app, "open-refused");
    settle(&mut app);
    assert_eq!(on_page(&mut app, |page, _| page.id), 2);
    assert!(has_label(&mut app, &said));
    // An editor doesn't hide it.
    click_id(&mut app, "edit-page-button");
    settle(&mut app);
    assert!(has_label(&mut app, &said));
}

/// Enter stays on the same label when it goes off and on.
#[gpui_kit::test]
fn labels_keep_their_place(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    let labels = ["a", "b"].map(String::from).to_vec();
    let all = labels.clone();
    put(&mut app, |page| page.extras.as_mut().unwrap().labels = all);
    says(&mut app, WikiEvent::Changed(vec![2]));
    choose(&mut app, "Labels…");
    press(&mut app, "down");
    press(&mut app, "enter");
    settle(&mut app);
    let now = page(&mut app).extras.unwrap().labels;
    assert_eq!(now.len(), 1);
    press(&mut app, "enter");
    settle(&mut app);
    let mut now = page(&mut app).extras.unwrap().labels;
    now.sort();
    assert_eq!(now, labels);
}

/// With two pages, the palette is about the one with the keyboard.
#[gpui_kit::test]
fn palette_of_the_page_at_the_side(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    put(&mut app, |page| {
        page.extras.as_mut().unwrap().starred = true
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    let names = |app: &mut TestApp, read: Option<u64>| {
        with(app, |shell, _, cx| {
            shell.wiki.palette_page.set(read);
            let all = super::actions::commands(shell, cx).into_iter();
            all.map(|it| it.name.to_string()).collect::<Vec<_>>()
        })
    };
    assert!(names(&mut app, Some(2)).contains(&"This page: Remove star".to_string()));
    with(&mut app, |shell, window, cx| {
        shell.open_content(3, None, How::Side, Where::Main, window, cx);
    });
    settle(&mut app);
    let all = names(&mut app, Some(3));
    assert!(
        !all.contains(&"This page: Remove star".to_string()),
        "{all:?}"
    );
    assert!(names(&mut app, Some(2)).contains(&"This page: Remove star".to_string()));

    // From the keyboard, on the page that has it.
    with(&mut app, |shell, window, cx| {
        let page = shell.shown_pages()[1].clone().unwrap();
        page.read(cx).focus(cx).focus(window, cx);
    });
    press(&mut app, "secondary-k");
    settle(&mut app);
    type_text(&mut app, "This page: Star");
    settle(&mut app);
    press(&mut app, "enter");
    let all = edits(&mut app);
    assert_eq!((all.len(), &*all[0].step, all[0].content), (1, "star", 3));
}

#[gpui_kit::test]
fn not_allowed(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    put(&mut app, |page| page.operations = Some(vec!["read".into()]));
    says(&mut app, WikiEvent::Changed(vec![2]));
    click_id(&mut app, "page-actions");
    for name in ["Page status…", "Labels…", "Restrictions…", "Change owner…"] {
        let label = format!("{name}. You can only look at this");
        assert!(has_label(&mut app, &label), "{label}");
    }
    press(&mut app, "escape");
    // The lock shows the list, and nothing else.
    click_id(&mut app, "page-lock");
    settle(&mut app);
    assert!(hears(
        &mut app,
        "restrictions-why-not",
        "You can only look at this."
    ));
    assert!(!is_on_screen(&mut app, "save-restrictions"));
    click_id(&mut app, "cancel-restrictions");
    settle(&mut app);
    click_id(&mut app, "page-actions");
    // Your own star has nothing to do with that.
    click_in_menu(&mut app, "Star");
    assert_eq!(steps(&mut app), ["star"]);
    // The status below the title is no button either.
    put(&mut app, |page| {
        page.operations = Some(vec!["read".into()]);
        page.extras.as_mut().unwrap().status = Some(status("Klaar"));
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    assert!(has_label(&mut app, "Status Klaar"));
    assert!(!is_on_screen(&mut app, "change-status"));
    let names = with(&mut app, |shell, _, cx| {
        let all = super::actions::commands(shell, cx).into_iter();
        all.map(|it| it.name.to_string()).collect::<Vec<_>>()
    });
    assert!(names.contains(&"This page: Remove star".to_string()));
    assert!(!names.iter().any(|it| it.contains("Labels")), "{names:?}");

    // The overview of a space has an owner that stays.
    go(&mut app, 1);
    click_id(&mut app, "page-actions");
    assert!(has_label(
        &mut app,
        "Change owner…. The overview of a space keeps its owner"
    ));
}

#[gpui_kit::test]
fn keyboard(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    let before = with(&mut app, |_, window, cx| window.focused(cx));
    press(&mut app, "secondary-k");
    type_text(&mut app, "this page: labels");
    press(&mut app, "enter");
    settle(&mut app);
    type_text(&mut app, "vat");
    press(&mut app, "enter");
    settle(&mut app);
    // Escape empties nothing and closes, and the keyboard is where it was.
    for _ in 0..2 {
        if is_on_screen(&mut app, "pick") {
            press(&mut app, "escape");
        }
    }
    settle(&mut app);
    assert!(!is_on_screen(&mut app, "pick"));
    assert_eq!(page(&mut app).extras.unwrap().labels, ["vat"]);
    let after = with(&mut app, |_, window, cx| window.focused(cx));
    assert!(before == after);
    assert_eq!(main(&mut app), Some(2));
}

/// The same list as on the page, with the same reasons.
#[gpui_kit::test]
fn from_the_tree(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    let open_menu = |app: &mut TestApp| {
        app.window(|window, cx| {
            window.right_click("tree-row-2", cx);
        });
        settle(app);
    };
    go(&mut app, 4);
    open_menu(&mut app);
    click_in_menu(&mut app, "Star");
    assert_eq!(steps(&mut app), ["star"]);
    assert!(page(&mut app).extras.unwrap().starred);
    open_menu(&mut app);
    click_in_menu(&mut app, "Remove star");
    assert_eq!(steps(&mut app), Vec::<String>::new());
}

/// Confluence makes a version for another status or owner. That isn't news about the text.
#[gpui_kit::test]
fn version_without_new_words(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    super::page_tests::scroll_to(&mut app, 30);
    let old = wiki(&mut app, |store| store.shown(2).unwrap().unwrap());
    put(&mut app, |page| page.version = Some(version(2)));
    wiki(&mut app, |store| {
        let same = Text {
            version: Some(version(2)),
            ..old
        };
        store.put_text(2, &same).unwrap();
    });
    says(&mut app, WikiEvent::Changed(vec![2]));
    assert!(!is_on_screen(&mut app, "page-changed"));
    assert!(on_page(&mut app, |page, _| !page.is_behind()));
}

/// The keys that Confluence has for a page.
#[gpui_kit::test]
fn keys_of_a_page(cx: &mut TestAppContext) {
    let (mut app, _) = start(cx, Made::default());
    press(&mut app, "ctrl-alt-f");
    assert_eq!(steps(&mut app), ["star"]);
    press(&mut app, "secondary-alt-s");
    assert!(app.cx.opened_url().unwrap().starts_with("mailto:"));
    for (key, id) in [("ctrl-alt-a", "Labels"), ("secondary-alt-w", "Watch")] {
        press(&mut app, key);
        settle(&mut app);
        assert!(
            app.window(|window, cx| window.has_active_dialog(cx)),
            "{key}"
        );
        assert!(has_label(&mut app, id), "{key}");
        press(&mut app, "escape");
        settle(&mut app);
        assert!(
            !app.window(|window, cx| window.has_active_dialog(cx)),
            "{key}"
        );
    }
    let has_details = |app: &mut TestApp| on_page(app, |page, _| page.shows_details());
    press(&mut app, "ctrl-shift-i");
    assert!(has_details(&mut app));
    // The UI kit has an inspector on the same keys, only in a debug build. It wins inside the page.
    app.window(|window, cx| window.blur(cx));
    press(&mut app, "ctrl-shift-i");
    assert!(!has_details(&mut app));
    press(&mut app, "ctrl-[");
    assert!(!is_on_screen(&mut app, "boards"));
    press(&mut app, "ctrl-[");
    let search = if cfg!(target_os = "macos") {
        "ctrl-alt-z"
    } else {
        "alt-shift-z"
    };
    press(&mut app, search);
    assert!(is_on_screen(&mut app, "palette"));
    press(&mut app, "escape");
    press(&mut app, "t");
    let here = with(&mut app, |shell, _, _| shell.screens.here.clone());
    let files = Screen::Wiki(WikiScreen::PageFiles { id: "2".into() });
    assert_eq!(here.unwrap().screen, files);
}
