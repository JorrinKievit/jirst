use std::{collections::HashMap, sync::Arc};

use chrono::Weekday;
use serde_json::{Value, json};

use super::*;
use crate::{
    board::{BoardKind, Sprint},
    model::Reference,
    query::{AnsweredBy, Results, SYSTEM_FILTERS},
    reports::{
        Source,
        count::{Slice, by_field, by_two},
        made::{CHOICE, DATE, FLAG, Made, POINTS, SPRINT, a_sprint, at, date},
        over_time::{self, Period},
    },
};

/// Every kind that the test site has: plugin and gadget, and the title there.
const ON_SITE: [(&str, &str); 31] = [
    ("com.atlassian.jira.gadgets:road-map-gadget", "Roadmap"),
    (
        "com.atlassian.jira.gadgets:favourite-filters-gadget",
        "Filters met ster",
    ),
    (
        "com.atlassian.jira.gadgets:assigned-to-me-gadget",
        "Aan mij toegewezen",
    ),
    (
        "com.atlassian.jira.gadgets:in-progress-gadget",
        "Werk in uitvoering",
    ),
    (
        "com.atlassian.jira.gadgets:voted-gadget",
        "Items waarop is gestemd",
    ),
    (
        "com.atlassian.jira.gadgets:watched-gadget",
        "Gevolgde items",
    ),
    (
        "com.atlassian.jira.gadgets:quicklinks-gadget",
        "Snelkoppelingen",
    ),
    (
        "com.atlassian.jira.gadgets:filter-results-gadget",
        "Filterresultaten",
    ),
    ("com.atlassian.jira.gadgets:stats-gadget", "Statistieken"),
    (
        "com.atlassian.jira.gadgets:two-dimensional-stats-gadget",
        "Tweedimensionaal",
    ),
    ("com.atlassian.jira.gadgets:project-gadget", "Projecten"),
    (
        "com.atlassian.jira.gadgets:pie-chart-gadget",
        "Cirkeldiagram",
    ),
    ("com.atlassian.jira.gadgets:heat-map-gadget", "Warmtekaart"),
    (
        "com.atlassian.jira.gadgets:resolution-time-gadget",
        "Oplostijd",
    ),
    (
        "com.atlassian.jira.gadgets:created-vs-resolved-issues-chart-gadget",
        "Gemaakt",
    ),
    (
        "com.atlassian.jira.gadgets:average-age-chart-gadget",
        "Gemiddelde leeftijd",
    ),
    (
        "com.atlassian.jira.gadgets:time-since-chart-gadget",
        "Tijd sinds",
    ),
    (
        "com.atlassian.jira.gadgets:recently-created-chart-gadget",
        "Onlangs gemaakt",
    ),
    ("com.atlassian.jira.gadgets:labels-gadget", "Labels"),
    (
        "com.atlassian.jira.ext.charting:timeinstatus-gadget",
        "Gemiddelde tijd",
    ),
    (
        "com.atlassian.jira.ext.charting:numberoftimesinstatus-gadget",
        "Aantal keren",
    ),
    (
        "com.atlassian.jira.ext.charting:workloadpie-gadget",
        "Werklast",
    ),
    (
        "com.atlassian.jira.ext.charting:firstresponse-gadget",
        "Eerste reactie",
    ),
    (
        "com.pyxis.greenhopper.jira:greenhopper-gadget-sprint-burndown",
        "Burndown",
    ),
    (
        "com.pyxis.greenhopper.jira:greenhopper-gadget-sprint-days-remaining",
        "Dagen over",
    ),
    (
        "com.pyxis.greenhopper.jira:greenhopper-gadget-sprint-health",
        "Gezondheid",
    ),
    (
        "com.atlassian.jira.atlassian-wallboard-plugin:spacer-gadget",
        "Leeg",
    ),
    (
        "com.atlassian.jira.ext.calendar:issuescalendar-gadget",
        "Kalender",
    ),
    (
        "com.atlassian.streams.streams-jira-plugin:activitystream-gadget",
        "Activiteit",
    ),
    (
        "com.atlassian.jira.gadgets:introduction-dashboard-item",
        "Inleiding",
    ),
    (
        "com.atlassian.jira.gadgets:bubble-chart-dashboard-item",
        "Bellen",
    ),
];

fn kind(id: &str) -> &'static GadgetKind {
    KINDS.iter().find(|kind| kind.id == id).unwrap()
}

fn address(module: &str) -> String {
    format!("rest/gadgets/1.0/g/{module}/gadgets/some-gadget.xml")
}

#[test]
fn every_kind() {
    for (module, title) in ON_SITE {
        let json = match module.ends_with("dashboard-item") {
            true => json!({"id": 1, "moduleKey": module, "title": title}),
            false => json!({"id": 1, "uri": address(module), "title": title}),
        };
        let Kind::Known(kind) = Kind::of(&json) else {
            panic!("{module}");
        };
        assert_eq!(kind.id, module.split_once(':').unwrap().1);
        assert!(
            kind.needs.iter().all(|ask| kind.asks.contains(ask)),
            "{module}"
        );
    }
    let name = |json: Value| match Kind::of(&json) {
        Kind::Browser { name } => name,
        Kind::Known(kind) => panic!("{}", kind.id),
    };
    let add_on = address("com.example.addon:pie-chart-gadget");
    assert_eq!(name(json!({"uri": add_on, "title": "Taart"})), "Taart");
    assert_eq!(
        name(json!({"uri": add_on, "title": ""})),
        "pie-chart-gadget"
    );
    assert_eq!(name(json!({"uri": "https://example.com/x.xml"})), "");
    let admin = address("com.atlassian.jira.gadgets:admin-gadget");
    assert_eq!(name(json!({"uri": admin})), "admin-gadget");
    assert_eq!(name(json!({"title": "Iets"})), "Iets");
}

/// Adds these to a made site.
fn add(made: &mut Made, kind: RefKind, all: Vec<Value>) {
    let all: Vec<Reference> = all
        .into_iter()
        .map(|json| Reference {
            kind,
            id: json["id"]
                .as_str()
                .map_or_else(|| json["id"].to_string(), String::from),
            name: json["name"].as_str().unwrap().into(),
            json,
        })
        .collect();
    made.store.save_references(&all).unwrap();
    made.names = Names::load(&made.store, "me").unwrap();
}

fn filter(id: u64, jql: &str) -> Value {
    json!({"id": id.to_string(), "name": format!("Filter {id}"), "jql": jql, "favourite": id < 50})
}

/// With filters 41, 42 (at Jira), 43 (which Jira refuses) and 51, and board 3 with sprint 21.
fn site(items: &[(&str, Value)], without: &[u64]) -> Made {
    let mut made = Made::with(items, without);
    let field = |id: &str| json!({"id": id, "name": id, "clauseNames": [id]});
    let columns = [
        "issuekey",
        "duedate",
        "updated",
        "resolutiondate",
        "votes",
        "statusCategory",
    ];
    add(&mut made, RefKind::Field, columns.map(field).into());
    let filters = vec![
        filter(41, "project = AB ORDER BY created ASC"),
        filter(42, "votes > 3"),
        filter(43, "votes > 4"),
        filter(51, "type = Story"),
    ];
    add(&mut made, RefKind::Filter, filters);
    let board = |id: u64| json!({"id": id, "name": "Board", "location": {"projectId": 1}});
    add(&mut made, RefKind::Board, vec![board(3), board(4)]);
    let mut settings = made.settings.clone();
    settings.kind = BoardKind::Scrum;
    settings.filter = Some("project = AB".into());
    settings.sprints = vec![a_sprint(21, "12-14T09", "12-29T09", None)];
    settings.estimate = Some(POINTS.into());
    made.store.save_board(&settings, &[]).unwrap();
    made.settings = settings;
    made
}

fn setup(change: impl FnOnce(&mut Setup)) -> Setup {
    let mut setup = Setup::default();
    change(&mut setup);
    setup
}

fn state(state: SetupState) -> (Value, Option<SetupFrom>) {
    match state {
        SetupState::Ready { setup, from } => (json!(setup), Some(from)),
        SetupState::Asks { known } => (json!(known), None),
    }
}

fn of_jira(made: &Made, id: &str, config: Value) -> (Value, Option<SetupFrom>) {
    state(setup_of(kind(id), None, None, Some(&config), &made.names))
}

#[test]
fn setup_from_jira() {
    let made = site(&[], &[]);
    let table = |setup: &mut Setup| {
        setup.number = Some(20);
        setup.columns = Some(vec!["issuekey".into(), "summary".into()]);
    };
    let filter = |setup: &mut Setup| setup.source = Some(Source::Filter("41".into()));
    let space = |setup: &mut Setup| setup.source = Some(Source::Space("2".into()));
    let months = |setup: &mut Setup| {
        space(setup);
        (setup.period, setup.days) = (Some(Period::Month), Some(90));
    };
    let board = |setup: &mut Setup| setup.board = Some("3".into());
    let rows = json!({"isConfigured": "true", "num": "20", "columnNames": "issuekey|summary"});
    let with = |more: Value, base: &Value| {
        let mut all = base.clone();
        all.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        all
    };
    let every = json!({"projectOrFilterId": "project-2", "periodName": "monthly",
        "daysprevious": "90"});
    let time = |name: &str| {
        json!({"projectOrFilterId": "filter-41", "statistictype": "assignees",
        "issuetimetype": name})
    };
    let scrum = json!({"rapidViewId": "3", "sprintId": "auto"});
    let all = [
        ("assigned-to-me-gadget", rows.clone(), setup(table)),
        ("in-progress-gadget", rows.clone(), setup(table)),
        (
            "voted-gadget",
            with(json!({"showResolved": "true"}), &rows),
            setup(|it| {
                table(it);
                it.resolved = Some(true);
            }),
        ),
        (
            "watched-gadget",
            with(json!({"showResolved": "false"}), &rows),
            setup(|it| {
                table(it);
                it.resolved = Some(false);
            }),
        ),
        (
            "filter-results-gadget",
            with(json!({"filterId": "41"}), &rows),
            setup(|it| {
                table(it);
                filter(it);
            }),
        ),
        (
            "filter-results-gadget",
            json!({"filterId": "filter-41", "columnNames": "--Default--"}),
            setup(filter),
        ),
        (
            "favourite-filters-gadget",
            json!({"showCounts": "false"}),
            setup(|it| it.counts = Some(false)),
        ),
        (
            "project-gadget",
            json!({"projectsOrCategories": "1|2"}),
            setup(|it| it.spaces = vec!["1".into(), "2".into()]),
        ),
        (
            "project-gadget",
            json!({"projectsOrCategories": "allprojects"}),
            setup(|_| {}),
        ),
        (
            "introduction-dashboard-item",
            json!({"title": "Hoi", "html": "<b>Hi</b>"}),
            setup(|it| it.text = Some(Text::Html("<b>Hi</b>".into()))),
        ),
        (
            "activitystream-gadget",
            json!({"isConfigured": "true", "numofentries": "5",
            "keys": "__all_projects__", "title": "Your Company JIRA"}),
            setup(|it| it.number = Some(5)),
        ),
        (
            "labels-gadget",
            json!({"projectid": "1", "fieldId": "labels"}),
            setup(|it| {
                it.spaces = vec!["1".into()];
                it.field = Some("labels".into());
            }),
        ),
        (
            "road-map-gadget",
            json!({"projectsOrCategories": "1", "days": "60", "num": "5"}),
            setup(|it| {
                it.spaces = vec!["1".into()];
                (it.days, it.number) = (Some(60), Some(5));
            }),
        ),
        (
            "issuescalendar-gadget",
            json!({"projectOrFilterId": "filter-41",
            "dateFieldName": DATE, "displayVersions": "false"}),
            setup(|it| {
                filter(it);
                it.date_field = Some(DATE.into());
                it.versions = Some(MarkedVersions::None);
            }),
        ),
        (
            "stats-gadget",
            json!({"projectOrFilterId": "filter-41", "statType": "statuses",
            "sortBy": "total", "sortDirection": "desc", "includeResolvedIssues": "true"}),
            setup(|it| {
                filter(it);
                it.field = Some("status".into());
                it.order = Some(SortBy {
                    count: true,
                    descending: true,
                });
                it.resolved = Some(true);
            }),
        ),
        (
            "two-dimensional-stats-gadget",
            json!({"filterId": "41", "xstattype": "sprint",
            "ystattype": CHOICE, "numberToShow": "8", "showTotals": "false"}),
            setup(|it| {
                filter(it);
                it.field = Some(SPRINT.into());
                it.second_field = Some(CHOICE.into());
                (it.number, it.totals) = (Some(8), Some(false));
            }),
        ),
        (
            "pie-chart-gadget",
            json!({"projectOrFilterId": "project-2", "statType": "allFixfor"}),
            setup(|it| {
                space(it);
                it.field = Some("fixVersions".into());
            }),
        ),
        (
            "heat-map-gadget",
            json!({"projectOrFilterId": "project-2", "statType": "labels"}),
            setup(|it| {
                space(it);
                it.field = Some("labels".into());
            }),
        ),
        (
            "workloadpie-gadget",
            time("timespent"),
            setup(|it| {
                filter(it);
                it.field = Some("assignee".into());
                it.which_time = Some(WhichTime::Spent);
            }),
        ),
        (
            "created-vs-resolved-issues-chart-gadget",
            with(
                json!({"isCumulative": "true",
            "showUnresolvedTrend": "false", "versionLabel": "major"}),
                &every,
            ),
            setup(|it| {
                months(it);
                (it.add_up, it.trend) = (Some(true), Some(false));
                it.versions = Some(MarkedVersions::Major);
            }),
        ),
        (
            "recently-created-chart-gadget",
            every.clone(),
            setup(months),
        ),
        ("resolution-time-gadget", every.clone(), setup(months)),
        ("average-age-chart-gadget", every.clone(), setup(months)),
        ("firstresponse-gadget", every.clone(), setup(months)),
        (
            "time-since-chart-gadget",
            with(
                json!({"dateField": "created",
            "isCumulative": "false"}),
                &every,
            ),
            setup(|it| {
                months(it);
                it.date_field = Some("created".into());
                it.add_up = Some(false);
            }),
        ),
        (
            "timeinstatus-gadget",
            with(json!({"statuses": "3|4"}), &every),
            setup(|it| {
                months(it);
                it.statuses = vec!["3".into(), "4".into()];
            }),
        ),
        (
            "numberoftimesinstatus-gadget",
            with(json!({"statuses": "3"}), &every),
            setup(|it| {
                months(it);
                it.statuses = vec!["3".into()];
            }),
        ),
        (
            "bubble-chart-dashboard-item",
            json!({"projectOrFilterId": "project-2",
            "bubbleType": "votes"}),
            setup(|it| {
                space(it);
                it.bubble_size = Some(BubbleSize::Votes);
            }),
        ),
        (
            "greenhopper-gadget-sprint-burndown",
            scrum.clone(),
            setup(board),
        ),
        (
            "greenhopper-gadget-sprint-days-remaining",
            json!({"rapidViewId": "3", "sprintId": "20"}),
            setup(|it| {
                board(it);
                it.sprint = Some(20);
            }),
        ),
        (
            "greenhopper-gadget-sprint-health",
            with(json!({"showAssignees": "false"}), &scrum),
            setup(|it| {
                board(it);
                it.assignees = Some(false);
            }),
        ),
    ];
    for (id, config, expected) in all {
        let (found, from) = of_jira(&made, id, config);
        assert_eq!(found, json!(expected), "{id}");
        assert_eq!(from, Some(SetupFrom::Jira), "{id}");
    }

    // The rest stays when something doesn't exist here.
    for (id, gone, left) in [
        (
            "filter-results-gadget",
            json!({"filterId": "999", "num": "20"}),
            setup(|it| it.number = Some(20)),
        ),
        (
            "pie-chart-gadget",
            json!({"projectOrFilterId": "project-999", "statType": "labels"}),
            setup(|it| it.field = Some("labels".into())),
        ),
        (
            "pie-chart-gadget",
            json!({"projectOrFilterId": "project-2", "statType": "customfield_999"}),
            setup(space),
        ),
        (
            "greenhopper-gadget-sprint-burndown",
            json!({"rapidViewId": "999", "sprintId": "20"}),
            setup(|it| it.sprint = Some(20)),
        ),
        (
            "greenhopper-gadget-sprint-burndown",
            json!({"rapidViewId": "3", "sprintId": "999"}),
            setup(board),
        ),
    ] {
        assert_eq!(of_jira(&made, id, gone), (json!(left), None), "{id}");
    }
}

#[test]
fn setup_never_guesses() {
    let made = site(&[], &[]);
    let pie = |more: Value| {
        let mut config = json!({"projectOrFilterId": "filter-41", "statType": "labels"});
        config
            .as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        of_jira(&made, "pie-chart-gadget", config).1
    };
    assert_eq!(pie(json!({"madeUp": 3})), Some(SetupFrom::Jira));
    for wrong in [
        json!({"projectOrFilterId": "filter-abc"}),
        json!({"projectOrFilterId": "41"}),
        json!({"projectOrFilterId": "category-41"}),
        json!({"projectOrFilterId": 41}),
        json!({"projectOrFilterId": null}),
        json!({"statType": "favourites"}),
        json!({"statType": "summary"}),
        json!({"statType": 5}),
    ] {
        assert_eq!(pie(wrong.clone()), None, "{wrong}");
    }
    let bars = |name: &str, value: Value| {
        let mut config = json!({"projectOrFilterId": "filter-41", "periodName": "daily",
            "daysprevious": "30"});
        config[name] = value;
        of_jira(&made, "resolution-time-gadget", config).1
    };
    assert_eq!(bars("periodName", json!("weekly")), Some(SetupFrom::Jira));
    assert_eq!(bars("periodName", json!("fortnightly")), None);
    for days in ["0", "-3", "many", "3.5"] {
        assert_eq!(bars("daysprevious", json!(days)), None);
    }
    for config in [
        json!([]),
        json!("x"),
        json!({"isConfigured": "true"}),
        json!({}),
    ] {
        assert_eq!(of_jira(&made, "pie-chart-gadget", config).1, None);
    }
    // Nobody has to choose anything here.
    let from = |id, config| of_jira(&made, id, config).1;
    let mine = "assigned-to-me-gadget";
    assert_eq!(
        from(mine, json!({"isConfigured": "true"})),
        Some(SetupFrom::Nothing)
    );
    assert_eq!(from(mine, json!({"num": 5})), None);
    assert_eq!(from("activitystream-gadget", json!({"keys": "AB"})), None);
    let none = setup_of(kind(mine), None, None, None, &made.names);
    assert_eq!(state(none).1, Some(SetupFrom::Nothing));
}

#[test]
fn newest_setup_wins() {
    let made = site(&[], &[]);
    let pie = kind("pie-chart-gadget");
    let chosen = |field: &str| {
        setup(|it| {
            it.source = Some(Source::Filter("51".into()));
            it.field = Some(field.into());
        })
    };
    let before = json!({"projectOrFilterId": "filter-41", "statType": "labels", "a": "b"});
    let ours = stored_setup(&chosen("status"), Some(&before));
    let look = |jiras: Option<&Value>| {
        let (setup, from) = state(setup_of(pie, None, Some(&ours), jiras, &made.names));
        (setup["field"].as_str().unwrap().to_string(), from.unwrap())
    };
    let of = |field: &str, from| (field.to_string(), from);
    assert_eq!(look(Some(&before)), of("status", SetupFrom::Jirst));
    // The order of the names says nothing.
    let same = json!({"a": "b", "statType": "labels", "projectOrFilterId": "filter-41"});
    assert_eq!(look(Some(&same)), of("status", SetupFrom::Jirst));
    let newer = json!({"projectOrFilterId": "filter-41", "statType": "assignees"});
    assert_eq!(look(Some(&newer)), of("assignee", SetupFrom::Jira));
    let unreadable = json!({"projectOrFilterId": "filter-41", "statType": "?"});
    assert_eq!(
        look(Some(&unreadable)),
        of("status", SetupFrom::JirstBeforeJira)
    );
    assert_eq!(
        look(Some(&json!({"a": "c"}))),
        of("status", SetupFrom::JirstBeforeJira)
    );
    assert_eq!(look(None), of("status", SetupFrom::JirstBeforeJira));

    let mine = chosen("reporter");
    let found = setup_of(pie, Some(&mine), Some(&ours), Some(&newer), &made.names);
    assert_eq!(state(found), (json!(mine), Some(SetupFrom::Mine)));
}

#[test]
fn damaged_setup() {
    let made = site(&[], &[]);
    let good = stored_setup(
        &setup(|it| {
            it.source = Some(Source::Filter("41".into()));
            it.field = Some("labels".into());
        }),
        None,
    );
    let from = |ours: &Value| {
        let pie = kind("pie-chart-gadget");
        state(setup_of(pie, None, Some(ours), None, &made.names)).1
    };
    assert_eq!(from(&good), Some(SetupFrom::Jirst));
    let with = |change: &dyn Fn(&mut Value)| {
        let mut ours = good.clone();
        change(&mut ours);
        from(&ours)
    };
    assert_eq!(with(&|it| it["version"] = json!(2)), None);
    assert_eq!(with(&|it| it["more"] = json!(2)), None);
    assert_eq!(with(&|it| it["setup"]["more"] = json!(2)), None);
    assert_eq!(with(&|it| it["setup"]["source"] = json!("41")), None);
    assert_eq!(with(&|it| it["setup"] = json!([])), None);
    assert_eq!(from(&json!("text")), None);
    // One that an older Jirst wrote without something that came later.
    let without = with(&|it| drop(it["setup"].as_object_mut().unwrap().remove("counts")));
    assert_eq!(without, Some(SetupFrom::Jirst));
}

fn show_with(made: &Made, id: &str, setup: &Setup, refused: &HashMap<String, String>) -> Content {
    let here = Here {
        store: &made.store,
        index: &made.index,
        names: &made.names,
        days: &made.days,
        now: made.now,
        refused,
        shared: &Shared::default(),
    };
    fill(kind(id), setup, here).unwrap()
}

fn show(made: &Made, id: &str, setup: &Setup) -> Content {
    show_with(made, id, setup, &HashMap::new())
}

fn problem(content: Content) -> Problem {
    match content.filled {
        Filled::Problem(problem) => problem,
        _ => panic!("it shows something"),
    }
}

macro_rules! shown {
    ($content:expr, $shape:pat => $value:expr) => {
        match $content.filled {
            $shape => $value,
            Filled::Problem(_) => panic!("a problem"),
            _ => panic!("another shape"),
        }
    };
}

fn person(id: &str) -> Value {
    json!({"accountId": id, "displayName": id.to_uppercase()})
}

/// Finished and open work with labels, people, comments, votes and dates.
fn work() -> Made {
    let comment = |who: &str, when: &str| {
        json!({"id": when, "author": person(who),
        "created": format!("2026-{when}:00:00.000+0000"),
        "body": {"type": "doc", "content": [{"type": "paragraph",
            "content": [{"type": "text", "text": "Some words"}]}]}})
    };
    site(
        &[
            (
                "1@12-01T09 3@12-02T09 2@12-04T09",
                json!({"labels": ["a", "b"],
                "assignee": person("me"), "creator": person("kim"), "reporter": person("kim"),
                "duedate": "2026-12-20",
                "fixVersions": [{"id": "72", "name": "2.0"}, {"id": "75", "name": "4.0"}]}),
            ),
            (
                "1@12-10T09 3@12-12T09",
                json!({"labels": ["a"], "assignee": person("me"),
                "creator": person("kim"), "reporter": person("kim"), "duedate": "2026-12-28",
                "votes": {"votes": 4}, "fixVersions": [{"id": "75", "name": "4.0"}],
                "comment": {"comments": [comment("kim", "12-13T09"), comment("lee", "12-14T09"),
                    comment("lee", "12-15T09")]}, "updated": "2026-12-15T09:00:00.000+0000",
                "timeestimate": 3600}),
            ),
            (
                "1@12-20T09",
                json!({"assignee": person("lee"), "creator": person("me"),
                "priority": {"id": "3", "name": "High"}, "timeestimate": 7200}),
            ),
        ],
        &[],
    )
}

#[test]
fn fills_like_the_reports() {
    let mut made = work();
    let version = |id: u64, day: &str, more: Value| {
        let mut json = json!({"id": id.to_string(), "name": format!("{}.0", id - 71),
            "projectId": 1, "releaseDate": day, "released": false, "archived": false});
        json.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        json
    };
    let versions = vec![
        version(75, "2027-01-10", json!({})),
        version(76, "2027-01-11", json!({"archived": true})),
        version(77, "2027-03-10", json!({})),
    ];
    add(&mut made, RefKind::Version, versions);
    let made = &made;
    let lookup = made.lookup();
    let all = [1, 2, 3];
    let from = |change: &dyn Fn(&mut Setup)| {
        setup(|it| {
            it.source = Some(Source::Filter("41".into()));
            change(it);
        })
    };
    let none = Setup::default();

    let table = show(made, "assigned-to-me-gadget", &none);
    assert!(
        table
            .jql
            .as_deref()
            .unwrap()
            .starts_with("assignee = currentUser()")
    );
    assert!(table.by == Some(AnsweredBy::Jirst));
    // Nobody signs in as "me" here but the names do.
    let (ids, rows, columns) = shown!(table, Filled::Table { results, rows, columns }
        => (results.ids, rows, columns));
    assert_eq!((ids, rows), (vec![2], 10));
    assert_eq!(columns, ["issuetype", "issuekey", "priority", "summary"]);
    let table = show(made, "in-progress-gadget", &none);
    assert_eq!(
        shown!(table, Filled::Table { results, .. } => results.ids),
        [2]
    );
    let chosen = from(&|it| (it.number, it.columns) = (Some(3), Some(vec!["summary".into()])));
    let table = show(made, "filter-results-gadget", &chosen);
    let (ids, rows, columns) = shown!(table, Filled::Table { results, rows, columns }
        => (results.ids, rows, columns));
    assert_eq!(
        (ids, rows, columns),
        (all.into(), 3, vec!["summary".into()])
    );

    let filters = shown!(show(made, "favourite-filters-gadget", &none), Filled::Filters(it) => it);
    let count = |at: usize| filters[at].count.clone();
    let three = Count {
        items: 3,
        complete: true,
        only_copied_spaces: false,
    };
    assert!(count(0) == Some(Ok(three)) && filters.len() == 3 && filters[0].name == "Filter 41");
    assert!(matches!(count(1), Some(Err(Problem::NeedsJira { .. }))));
    let quiet = setup(|it| it.counts = Some(false));
    let filters = shown!(show(made, "favourite-filters-gadget", &quiet), Filled::Filters(it) => it);
    assert!(filters.iter().all(|it| it.count.is_none()));

    let spaces = shown!(show(made, "project-gadget", &none), Filled::Spaces(it) => it);
    let first = &spaces[0];
    assert_eq!(
        (spaces.len(), &*first.key, first.board.as_deref()),
        (2, "AB", Some("3"))
    );
    assert!(first.has_versions && spaces[1].board.is_none());
    let one = setup(|it| it.spaces = vec!["2".into()]);
    let spaces = shown!(show(made, "project-gadget", &one), Filled::Spaces(it) => it);
    assert_eq!(spaces.len(), 1);

    let text = |html: &str| {
        let setup = setup(|it| it.text = Some(Text::Html(html.into())));
        let content = show(made, "introduction-dashboard-item", &setup);
        shown!(content, Filled::Text { document, left_out }
            => (crate::adf::plain(&document), left_out))
    };
    assert_eq!(text("<h1>Hi</h1><p>all</p>"), ("Hi all".into(), false));
    let (words, left_out) = text("<p>Hi</p><SCRIPT>steal()</SCRIPT><img src=https://x/y.png>");
    assert!(left_out && words == "Hi");

    let labels = setup(|it| it.spaces = vec!["1".into()]);
    let content = show(made, "labels-gadget", &labels);
    assert_eq!(content.jql.as_deref(), Some("project in (AB)"));
    let slices = shown!(content, Filled::Slices { slices, .. } => slices);
    let names = |slices: &[Slice]| {
        let name = |it: &Slice| {
            it.value
                .as_ref()
                .map_or("none".into(), |it| it.name.clone())
        };
        slices
            .iter()
            .map(|it| format!("{} {}", name(it), it.count()))
            .collect::<Vec<_>>()
    };
    assert_eq!(names(&slices), ["a 2", "b 1"]);

    let due = setup(|it| it.days = Some(30));
    let due = shown!(show(made, "road-map-gadget", &due), Filled::Versions(it) => it);
    let due: Vec<_> = due
        .iter()
        .map(|it| (&*it.name, it.day, it.resolved, it.all))
        .collect();
    assert_eq!(due, [("4.0", date("2027-01-10"), 1, 2)]);

    let content = show(made, "issuescalendar-gadget", &from(&|_| {}));
    let (items, versions) = shown!(content, Filled::Calendar { items, versions }
        => (items, versions));
    assert_eq!(items, [(date("2026-12-20"), 1), (date("2026-12-28"), 2)]);
    let first = versions.iter().find(|it| it.name == "1.0").unwrap();
    assert_eq!(first.day, date("2026-12-10"));
    let quiet = from(&|it| it.versions = Some(MarkedVersions::None));
    let content = show(made, "issuescalendar-gadget", &quiet);
    assert!(shown!(content, Filled::Calendar { versions, .. } => versions.is_empty()));

    let by_label = |it: &mut Setup| it.field = Some("labels".into());
    let content = show(made, "stats-gadget", &from(&by_label));
    assert!(
        content
            .jql
            .as_deref()
            .unwrap()
            .contains("resolution = Unresolved")
    );
    let (slices, total) = shown!(content, Filled::Slices { slices, total } => (slices, total));
    assert_eq!(
        (names(&slices), total),
        (vec!["a 1".into(), "none 1".into()], 2)
    );
    let sorted = |field: &str, count, descending| {
        let setup = from(&|it| {
            it.field = Some(field.into());
            it.resolved = Some(true);
            it.order = Some(SortBy { count, descending });
        });
        let content = show(made, "stats-gadget", &setup);
        shown!(content, Filled::Slices { slices, .. } => names(&slices))
    };
    assert_eq!(sorted("labels", false, false), ["a 2", "b 1", "none 1"]);
    assert_eq!(sorted("labels", false, true), ["b 1", "a 2", "none 1"]);
    assert_eq!(sorted("labels", true, false), ["b 1", "a 2", "none 1"]);
    assert_eq!(sorted("labels", true, true), ["a 2", "b 1", "none 1"]);
    // As in the list of the site.
    assert_eq!(
        sorted("status", false, false),
        ["To Do 1", "Doing 1", "Done 1"]
    );

    for id in ["pie-chart-gadget", "heat-map-gadget"] {
        let content = show(made, id, &from(&by_label));
        let slices = shown!(content, Filled::Slices { slices, total: 3 } => slices);
        assert!(slices == by_field(&all, "labels", &lookup), "{id}");
    }
    let two = from(&|it| {
        by_label(it);
        it.second_field = Some("status".into());
    });
    let content = show(made, "two-dimensional-stats-gadget", &two);
    let grid = shown!(content, Filled::Grid { grid, rows: 5, totals: true } => grid);
    let report = by_two(&all, "labels", "status", &lookup);
    assert!(grid.cells == report.cells && grid.xs == report.xs && grid.total == 3);

    let who = from(&|it| it.field = Some("assignee".into()));
    let content = show(made, "workloadpie-gadget", &who);
    let loads = shown!(content, Filled::Loads { loads, which: WhichTime::Left, whole, without }
        => (loads, whole, without));
    assert_eq!((loads.1, loads.2), (10_800., 1));
    let loads = loads.0;
    let left: Vec<_> = loads.iter().map(|it| it.time.left).collect();
    assert_eq!(left, [Some(3600.), Some(7200.)]);

    let (per, days) = (Period::Week, 30);
    let weeks = |it: &mut Setup| (it.period, it.days) = (Some(per), Some(days));
    let content = show(
        made,
        "created-vs-resolved-issues-chart-gadget",
        &from(&weeks),
    );
    let chart = shown!(content, Filled::CreatedResolved { chart, trend: false } => chart);
    let report = over_time::created_resolved(&all, &lookup, per, days, true);
    let numbers = |it: &over_time::CreatedResolved| {
        let each = it.periods.iter();
        each.map(|it| (it.created_count, it.resolved_count, it.open))
            .collect::<Vec<_>>()
    };
    assert_eq!(numbers(&chart), numbers(&report));
    assert_eq!(chart.versions, report.versions);
    assert!(!chart.versions.is_empty());
    let quiet = from(&|it| it.versions = Some(MarkedVersions::None));
    let content = show(made, "created-vs-resolved-issues-chart-gadget", &quiet);
    assert!(shown!(content, Filled::CreatedResolved { chart, .. } => chart.versions.is_empty()));

    let content = show(made, "recently-created-chart-gadget", &from(&weeks));
    let report = over_time::recently_created(&all, &lookup, per, days);
    assert_eq!(shown!(content, Filled::RecentlyCreated(it) => it), report);
    let content = show(made, "resolution-time-gadget", &from(&weeks));
    let report = over_time::resolution_time(&all, &lookup, per, days);
    assert_eq!(shown!(content, Filled::Bars(it) => it), report);
    let content = show(made, "average-age-chart-gadget", &from(&weeks));
    let report = over_time::average_age(&all, &lookup, per, days);
    assert_eq!(shown!(content, Filled::Ages(it) => it), report);
    let content = show(made, "firstresponse-gadget", &from(&weeks));
    let responses = made.store.first_responses(&all).unwrap();
    let report = over_time::first_response(&all, &responses, &lookup, per, days);
    assert!(report.iter().any(|it| it.items == [2]));
    assert_eq!(shown!(content, Filled::Bars(it) => it), report);
    let content = show(
        made,
        "time-since-chart-gadget",
        &from(&|it| {
            weeks(it);
            it.date_field = Some("duedate".into());
        }),
    );
    let report = over_time::time_since(&all, "duedate", &lookup, per, days, false);
    assert_eq!(shown!(content, Filled::Bars(it) => it), report);

    let chosen = from(&|it| {
        weeks(it);
        it.statuses = vec!["3".into(), "1".into()];
    });
    for (id, what) in [
        ("timeinstatus-gadget", over_time::InStatus::Time),
        ("numberoftimesinstatus-gadget", over_time::InStatus::Times),
    ] {
        // It was in "Done" once, and no time at all.
        let used: &[&str] = match what {
            over_time::InStatus::Time => &["1", "3"],
            over_time::InStatus::Times => &["1", "3", "2"],
        };
        let report =
            over_time::in_status(&all, &lookup, per, days, what, &["3".into(), "1".into()]);
        let content = show(made, id, &chosen);
        assert_eq!(
            shown!(content, Filled::InStatus { periods, .. } => periods),
            report
        );
        // Without a choice, the ones that work was in.
        let content = show(made, id, &from(&weeks));
        let found = shown!(content, Filled::InStatus { statuses, periods, .. }
            => (statuses, periods));
        assert_eq!(found.0, used);
        assert!(found.1.iter().all(|(.., all)| all.len() == used.len()));
    }

    let content = show(made, "bubble-chart-dashboard-item", &from(&|_| {}));
    let bubbles = shown!(content, Filled::Bubbles { all, size: BubbleSize::People, .. } => all);
    let first = bubbles[0];
    assert_eq!((bubbles.len(), first.item, first.comments), (2, 2, 3));
    assert_eq!((first.people, first.votes, first.days), (2, 4, 14.125));

    assert!(matches!(
        show(made, "spacer-gadget", &none).filled,
        Filled::Nothing
    ));
    // A board is a source too.
    let board = setup(|it| {
        it.source = Some(Source::Board("3".into()));
        by_label(it);
    });
    let content = show(made, "pie-chart-gadget", &board);
    let slices = shown!(content, Filled::Slices { slices, .. } => slices);
    assert_eq!(names(&slices), ["a 2", "b 1", "none 1"]);
}

#[test]
fn problems() {
    let mut made = site(&[("1@12-15T09 sprint=21@12-15T10", json!({}))], &[1]);
    let from = |source| {
        setup(|it| {
            it.source = Some(source);
            it.field = Some("labels".into());
        })
    };
    let pie = |made: &Made, source, refused: &HashMap<_, _>| {
        problem(show_with(made, "pie-chart-gadget", &from(source), refused))
    };
    let none = HashMap::new();
    let by_filter = |id: &str| Source::Filter(id.into());
    assert!(pie(&made, by_filter("999"), &none) == Problem::FilterNotShared);
    let gone = pie(&made, Source::Space("999".into()), &none);
    assert!(gone == Problem::Gone(RefKind::Space));
    let gone = pie(&made, Source::Board("999".into()), &none);
    assert!(gone == Problem::Gone(RefKind::Board));
    let coming = pie(&made, Source::Board("4".into()), &none);
    assert!(coming == Problem::BoardComing);
    assert!(matches!(
        pie(&made, Source::Jql("type =".into()), &none),
        Problem::Refused(_)
    ));
    let asked = pie(&made, by_filter("42"), &none);
    assert!(
        asked
            == Problem::NeedsJira {
                jql: "votes > 3".into()
            }
    );
    let refused = HashMap::from([("votes > 4".to_string(), "No such field".to_string())]);
    let answer = pie(&made, by_filter("43"), &refused);
    assert!(answer == Problem::Refused("No such field".into()));
    let not_set_up = problem(show(&made, "pie-chart-gadget", &Setup::default()));
    assert!(not_set_up == Problem::NotSetUp);

    // The answer of Jira does it.
    let mut results = Results {
        ids: vec![1, 77],
        by: AnsweredBy::Jira {
            part: "votes".into(),
            at: made.now,
        },
        missing: 1,
        complete: true,
        failed: false,
        only_copied_spaces: false,
    };
    made.store.save_answer("votes > 3", &results).unwrap();
    let content = show(&made, "pie-chart-gadget", &from(by_filter("42")));
    assert_eq!(content.missing.not_copied, 1);
    assert!(matches!(content.by, Some(AnsweredBy::Jira { .. })));
    assert!(content.complete && matches!(content.filled, Filled::Slices { total: 1, .. }));
    // Someone stopped it halfway.
    results.complete = false;
    made.store.save_answer("votes > 3", &results).unwrap();
    assert!(!show(&made, "pie-chart-gadget", &from(by_filter("42"))).complete);
    let filters = show(&made, "favourite-filters-gadget", &Setup::default());
    let filters = shown!(filters, Filled::Filters(it) => it);
    let some = Count {
        items: 2,
        complete: false,
        only_copied_spaces: false,
    };
    assert!(filters.iter().any(|it| it.count == Some(Ok(some))));

    let history = show(&made, "timeinstatus-gadget", &from(by_filter("41")));
    assert!(problem(history) == Problem::HistoryComing(1));
    let content = show(&made, "average-age-chart-gadget", &from(by_filter("41")));
    assert_eq!(content.missing.history, 1);
    assert!(matches!(content.filled, Filled::Ages(_)));

    let burndown = |made: &Made, sprint: Option<u64>| {
        let setup = setup(|it| (it.board, it.sprint) = (Some("3".into()), sprint));
        problem(show(made, "greenhopper-gadget-sprint-burndown", &setup))
    };
    assert!(burndown(&made, None) == Problem::HistoryComing(1));
    assert!(burndown(&made, Some(999)) == Problem::Gone(RefKind::Sprint));
    let mut set_sprints = |sprints: Vec<Sprint>| {
        made.settings.sprints = sprints;
        made.store.save_board(&made.settings, &[]).unwrap();
        burndown(&made, None)
    };
    let one = |id| a_sprint(id, "12-14T09", "12-29T09", None);
    let both = [21, 22].map(|id| (id, one(id).name)).into();
    assert!(set_sprints(vec![one(21), one(22)]) == Problem::WhichSprint(both));
    assert!(
        set_sprints(vec![Sprint {
            active: false,
            ..one(21)
        }]) == Problem::NoSprint
    );
    made.settings.filter = Some("votes > 1".into());
    made.settings.sprints = vec![one(21)];
    made.store.save_board(&made.settings, &[]).unwrap();
    assert!(burndown(&made, None) == Problem::BoardComing);
}

#[test]
fn damaged_and_viewed() {
    let mut made = site(&[("1@12-15T09", json!({})), ("1@12-15T09", json!({}))], &[]);
    let viewed = Setup {
        source: Some(Source::Jql(
            "issuekey in issueHistory() ORDER BY lastViewed DESC".into(),
        )),
        ..Setup::default()
    };
    made.store
        .view(&crate::store::Viewed::Item(2), made.now)
        .unwrap();
    let content = show(&made, "filter-results-gadget", &viewed);
    assert_eq!(
        shown!(content, Filled::Table { results, .. } => results.ids),
        [2]
    );

    // Only the gadget that needs it says so.
    let sql = "UPDATE work_item SET fields = json_set(fields, '$.comment.comments', json('{}'))";
    made.store.db.execute(sql, []).unwrap();
    let stream = show(&made, "activitystream-gadget", &Setup::default());
    assert!(problem(stream) == Problem::Unreadable);
    let sql = "UPDATE work_item SET fields = '{'";
    made.store.db.execute(sql, []).unwrap();
    let stream = show(&made, "activitystream-gadget", &Setup::default());
    assert!(problem(stream) == Problem::Unreadable);
}

#[test]
fn sprint_health_numbers() {
    let link = |to: &str| {
        json!({"issuelinks": [{"id": "1", "type": {"id": "1"},
        "inwardIssue": {"id": to}}], "assignee": person("me")})
    };
    let points = |moves: &str, points: u64| format!("{moves} points={points}@12-10T09");
    let moves = [
        points("1@12-10T09 sprint=21@12-14T08 2@12-15T09", 3),
        points("1@12-10T09 sprint=21@12-14T08", 5),
        points("1@12-10T09 sprint=21@12-16T08", 2),
        points("1@12-10T09", 8),
    ];
    let flag = json!({FLAG: [{"id": "1", "value": "Impediment"}], "assignee": person("lee")});
    let more = [
        json!({"assignee": person("kim")}),
        link("4"),
        flag,
        json!({}),
    ];
    let items: Vec<_> = moves.iter().map(|it| &**it).zip(more).collect();
    let mut made = site(&items, &[]);
    made.days.off = vec![Weekday::Sat, Weekday::Sun];
    // From Monday 14 December at 9:00 to Tuesday the 29th at 9:00 are eleven working days, and
    // now is Thursday the 24th at noon.
    let board = setup(|it| it.board = Some("3".into()));
    let content = show(&made, "greenhopper-gadget-sprint-health", &board);
    assert_eq!(content.missing, Default::default());
    let (sprint, health) = shown!(content, Filled::Health { sprint, health } => (sprint, health));
    assert_eq!((sprint.id, health.done, health.scope), (21, 3., 10.));
    assert_eq!(health.by, POINTS);
    assert!((health.time_gone.unwrap() - 8.125 / 11.).abs() < 1e-9);
    assert_eq!(health.scope_change, Some(2. / 8.));
    assert_eq!((health.flagged, health.blocked), (vec![3], vec![2]));
    let names: Vec<_> = health.assignees.iter().map(|it| &*it.name).collect();
    assert_eq!(names, ["KIM", "LEE", "ME"]);
    let quiet = setup(|it| (it.board, it.assignees) = (Some("3".into()), Some(false)));
    let content = show(&made, "greenhopper-gadget-sprint-health", &quiet);
    assert!(shown!(content, Filled::Health { health, .. } => health.assignees.is_empty()));

    let content = show(&made, "greenhopper-gadget-sprint-burndown", &board);
    let (report, by) = shown!(content, Filled::Burndown { report, by, .. } => (report, by));
    assert_eq!((report.committed, report.completed, &*by), (8., 3., POINTS));

    let left = |made: &Made| {
        let content = show(made, "greenhopper-gadget-sprint-days-remaining", &board);
        shown!(content, Filled::DaysLeft { left, .. } => left)
    };
    // Thursday, Friday, Monday and Tuesday.
    assert_eq!(left(&made), Left::Days(4));
    made.now = at("12-31T12");
    assert_eq!(left(&made), Left::Ended(2));
}

#[test]
fn quick_links_and_activity() {
    let made = work();
    let content = show(&made, "quicklinks-gadget", &Setup::default());
    let links = shown!(content, Filled::Links(links) => links);
    assert_eq!(links, SYSTEM_FILTERS);
    // `system_filters_can_be_read` runs them.

    let activity = |change: &dyn Fn(&mut Setup)| {
        let content = show(&made, "activitystream-gadget", &setup(change));
        let all = shown!(content, Filled::Activity(all) => all);
        let each = all.iter().map(|it| {
            let who = it.who.as_ref().map_or("?", |who| &who.id);
            let did = match &it.did {
                Did::Created => "created".into(),
                Did::Commented(text) => format!("said {text}"),
                Did::Changed(all) => {
                    let fields = all.iter().map(|it| format!("{:?}", it.field));
                    fields.collect::<Vec<_>>().join(" ")
                }
            };
            format!("{} {} {who} {did}", it.at.format("%m-%d"), it.item)
        });
        each.collect::<Vec<_>>()
    };
    assert_eq!(
        activity(&|_| {}),
        [
            "12-20 3 me created",
            "12-15 2 lee said Some words",
            "12-14 2 lee said Some words",
            "12-13 2 kim said Some words",
            "12-12 2 ? Status",
            "12-10 2 kim created",
            "12-04 1 ? Resolution Status",
            "12-02 1 ? Status",
            "12-01 1 kim created",
        ]
    );
    let two = activity(&|it| it.number = Some(2));
    assert_eq!(two, ["12-20 3 me created", "12-15 2 lee said Some words"]);
    let theirs = activity(&|it| it.people = vec!["me".into()]);
    assert_eq!(theirs, ["12-20 3 me created"]);
    let some = activity(&|it| {
        it.source = Some(Source::Jql("resolution is not EMPTY".into()));
        it.number = Some(1);
    });
    assert_eq!(some, ["12-04 1 ? Resolution Status"]);
}

#[test]
fn stored_here() {
    let mut made = site(&[], &[]);
    let json = json!({"id": "7", "name": " Team ", "description": "", "isFavourite": true,
        "isWritable": true, "self": "https://x.atlassian.net/rest/api/3/dashboard/7",
        "view": "/jira/dashboards/7", "owner": person("me"), "editPermissions": [],
        "sharePermissions": [{"type": "global"}, {"type": "loggedin"}]});
    let default = json!({"id": "8", "name": "Default dashboard", "systemDashboard": true});
    add(&mut made, RefKind::Dashboard, vec![json, default]);
    let mut all = made.store.dashboards().unwrap();
    all.sort_by_key(|it| it.id.clone());
    let one = &all[0];
    assert_eq!(
        (&*one.name, one.may_edit, one.is_default),
        ("Team", true, false)
    );
    assert_eq!(one.url, "https://x.atlassian.net/jira/dashboards/7");
    assert!(one.viewers == [Share::Public, Share::Everyone] && one.editors.is_empty());
    assert!(all[1].is_default && all[1].owner.is_none() && !all[1].may_edit);

    // Those of Jira, until someone changes one.
    assert_eq!(made.store.starred_dashboards().unwrap(), ["7"]);
    made.store.star_dashboard("8", true).unwrap();
    made.store.star_dashboard("7", false).unwrap();
    assert_eq!(made.store.starred_dashboards().unwrap(), ["8"]);

    assert!(made.store.gadgets("7", &made.names).unwrap().is_none());
    let gadget = |id: u64, row: u64, column: u64| {
        RawGadget::new(json!({"id": id,
        "uri": address("com.atlassian.jira.gadgets:pie-chart-gadget"), "color": "purple",
        "title": "", "position": {"row": row, "column": column}}))
    };
    let raw = [gadget(1, 1, 0), gadget(2, 0, 1), gadget(3, 0, 0)];
    assert!(made.store.save_gadgets("7", &raw).unwrap());
    assert!(!made.store.save_gadgets("7", &raw).unwrap());
    let gadgets = made.store.gadgets("7", &made.names).unwrap().unwrap();
    let ids: Vec<_> = gadgets.iter().map(|it| it.id).collect();
    assert_eq!(ids, [3, 2, 1]);
    assert!(gadgets[0].colour == GadgetColour::Purple && gadgets[0].title.is_none());
    made.store
        .remove_reference(RefKind::Dashboard, "7")
        .unwrap();
    assert!(made.store.gadgets("7", &made.names).unwrap().is_none());
}

#[test]
fn says_that_only_some_spaces_are_copied() {
    let mut made = site(&[("1@12-01T09", json!({}))], &[]);
    let content = |made: &Made, id: &str| show(made, id, &Setup::default());
    let ids = ["activitystream-gadget", "road-map-gadget"];
    assert!(ids.iter().all(|id| !content(&made, id).only_copied_spaces));
    crate::sync::choose_spaces(&mut made.store, &["AB".into()]).unwrap();
    made.names = Names::load(&made.store, "me").unwrap();
    assert!(ids.iter().all(|id| content(&made, id).only_copied_spaces));
    let filters = content(&made, "favourite-filters-gadget");
    let filters = shown!(filters, Filled::Filters(it) => it);
    let count = filters[0].count.clone().unwrap().ok().unwrap();
    assert!(count.only_copied_spaces);
}

#[test]
fn for_yourself() {
    let mut made = site(&[], &[]);
    let raw = RawGadget {
        json: json!({"id": 5, "uri": address("com.atlassian.jira.gadgets:pie-chart-gadget"),
            "position": {"row": 0, "column": 0}}),
        jiras: Some(json!({"projectOrFilterId": "filter-41", "statType": "labels"})),
        ..RawGadget::new(Value::Null)
    };
    made.store
        .save_gadgets("7", std::slice::from_ref(&raw))
        .unwrap();
    let from = |made: &Made| {
        let gadgets = made.store.gadgets("7", &made.names).unwrap().unwrap();
        state(gadgets[0].setup.clone()).1
    };
    assert_eq!(from(&made), Some(SetupFrom::Jira));
    let mine = setup(|it| {
        it.source = Some(Source::Space("1".into()));
        it.field = Some("status".into());
    });
    made.store.set_my_setup(5, Some(&mine)).unwrap();
    assert_eq!(from(&made), Some(SetupFrom::Mine));
    // Sync doesn't touch it.
    made.store.save_gadgets("7", &[raw]).unwrap();
    assert_eq!(from(&made), Some(SetupFrom::Mine));
    made.store.set_my_setup(5, None).unwrap();
    assert_eq!(from(&made), Some(SetupFrom::Jira));
}

#[test]
fn gadgets_share_what_they_load() {
    let made = work();
    let shared = Shared::default();
    let past = |items: &[u64]| shared.past(&made.store, &made.index, items).unwrap();
    let ids: Vec<u64> = made.index.iter().map(|it| it.id).collect();
    let turned: Vec<u64> = ids.iter().rev().copied().collect();
    assert!(ids.len() > 2);
    assert!(Arc::ptr_eq(&past(&ids), &past(&turned)));
    assert!(Arc::ptr_eq(&past(&ids), &past(&ids[1..])));
    assert!(!Arc::ptr_eq(&past(&ids), &past(&ids[..1])));
}
