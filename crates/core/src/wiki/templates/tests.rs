use serde_json::json;

use super::*;

fn day() -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 12, 7).unwrap()
}

fn map(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(a, b)| ((*a).into(), (*b).into()))
        .collect()
}

fn from_storage(storage: &str) -> Template {
    let json = json!({"results": [{
        "templateId": "1", "name": "Welcome", "templateType": "page", "body": {"storage": {"value": storage}},
    }]});
    let listed = read(&json).unwrap();
    assert_eq!(listed.unreadable, 0);
    listed.templates.into_iter().next().unwrap()
}

fn filled(template: &Template, answers: &[(&str, &str)], words: &[(&str, &str)]) -> String {
    let filling = Filling {
        answers: &map(answers),
        words: &map(words),
        today: day(),
        me: "557058:me",
    };
    fill(template, &filling).unwrap()
}

const DECLARED: &str = r#"<at:declarations><at:string at:name="who" /><at:textarea at:columns="100" at:name="long" at:rows="5" /><at:list at:name="team"><at:option at:value="Sales &amp; co" /><at:option at:value="Support" /></at:list></at:declarations>"#;

#[test]
fn recorded_blueprints() {
    // The markup is what came. The words are made up.
    let json: Value = serde_json::from_str(include_str!("recorded.json")).unwrap();
    let listed = read(&json).unwrap();
    assert_eq!(listed.unreadable, 0);
    // Twelve came, and the list of all meeting notes is only for the blueprint.
    assert_eq!(listed.templates.len(), 11);

    let keys_asked: Vec<String> = serde_json::from_value(json["words"]["keys"].clone()).unwrap();
    let words = heard(&keys_asked, &json["words"]["adf"]).unwrap();
    for template in &listed.templates {
        assert_eq!(template.from, From::Blueprint);
        assert_eq!(template.variables, [], "{}", template.name);
        assert!(!built_in::is_key(&template.about), "{}", template.about);
        for key in keys(template).unwrap() {
            assert!(words.contains_key(&key), "{key}");
        }
        let text = fill(
            template,
            &Filling {
                answers: &HashMap::new(),
                words: &words,
                today: day(),
                me: "557058:me",
            },
        )
        .unwrap();
        assert!(!text.contains("at:"), "{}: {text}", template.name);
        assert!(!text.contains("\\u"), "{}", template.name);
        assert!(!text.contains("&amp;zwj;"), "{}", template.name);
        assert!(!text.contains("&lt;a href"), "{}", template.name);
        assert!(storage::is_whole(&text), "{}", template.name);
    }

    let notes = listed
        .templates
        .iter()
        .find(|one| one.name == "Meeting notes")
        .unwrap();
    let text = fill(
        notes,
        &Filling {
            answers: &HashMap::new(),
            words: &words,
            today: day(),
            me: "557058:me",
        },
    )
    .unwrap();
    assert!(text.contains(r#"<p><time datetime="2026-12-07" /></p>"#));
    assert!(text.contains(r#"<ac:link><ri:user ri:account-id="557058:me" /></ac:link>"#));
    assert!(text.contains(r#"ac:emoji-fallback="🗓""#));
    assert!(text.contains("Participants</h2>"));
}

#[test]
fn escaping() {
    let template = from_storage(&format!(
        r#"{DECLARED}<p title="x"><at:var at:name="who" />&nbsp;</p><p><at:var at:name="long" /></p>"#
    ));
    let text = filled(
        &template,
        &[
            ("who", "<b>&\"\u{1}\nJo"),
            ("long", "one <br/>\r\ntwo\n\nthree\n"),
        ],
        &[],
    );
    assert_eq!(
        text,
        "<p title=\"x\">&lt;b&gt;&amp;&quot; Jo&nbsp;</p><p>one &lt;br/&gt;<br/>two<br/><br/>three</p>"
    );
}

#[test]
fn one_name_three_places() {
    let template = from_storage(&format!(
        r#"{DECLARED}<h1><at:var at:name="who" /></h1><p><at:var at:name="team" /> <at:var at:name="who"></at:var></p><p><at:var at:name="who" /></p>"#
    ));
    let names: Vec<_> = template
        .variables
        .iter()
        .map(|one| one.name.as_str())
        .collect();
    // In the order of the text, and without "long", which isn't in it.
    assert_eq!(names, ["who", "team"]);
    assert_eq!(
        filled(&template, &[("who", "Kim"), ("team", "Support")], &[]),
        "<h1>Kim</h1><p>Support Kim</p><p>Kim</p>"
    );
}

#[test]
fn choice_without_answer() {
    let template = from_storage(&format!(
        r#"{DECLARED}<p><at:var at:name="team" />|<at:var at:name="who" /></p>"#
    ));
    let options = vec!["Sales & co".to_string(), "Support".to_string()];
    assert_eq!(template.variables[0].kind, Kind::Choice(options));
    assert_eq!(filled(&template, &[], &[]), "<p>Sales &amp; co|</p>");
}

/// A setting of a macro can have no `<br/>` and no other tags.
#[test]
fn plain_in_a_setting() {
    let template = from_storage(&format!(
        r#"{DECLARED}<ac:parameter ac:name="title"><at:var at:name="long" /><at:i18n at:key="a.b" at:rawxhtml="true" /></ac:parameter>"#
    ));
    assert_eq!(
        filled(&template, &[("long", "one\ntwo")], &[("a.b", "<em>x</em>")]),
        r#"<ac:parameter ac:name="title">one twox</ac:parameter>"#
    );
}

/// Only what Confluence marks as its own is filled in by itself. Someone can have a variable with the same name.
#[test]
fn own_variable_with_a_known_name() {
    let template = from_storage(
        r#"<at:declarations><at:string at:name="documentOwner" /></at:declarations><p><at:var at:name="documentOwner" /><at:var at:name="owner" at:rawxhtml="true" /></p>"#,
    );
    assert_eq!(template.variables.len(), 2);
    assert_eq!(
        filled(
            &template,
            &[("documentOwner", "Kim"), ("owner", "<Jo>")],
            &[]
        ),
        "<p>Kim&lt;Jo&gt;</p>"
    );
}

#[test]
fn words_of_confluence() {
    let template = from_storage(
        r#"<h2><at:i18n at:key="plan.goals.heading"/></h2><p><at:i18n at:key="plan.next-steps.placeholder2"/><at:i18n at:key="Purpose:"/><at:i18n at:key="plan.link" at:rawxhtml="true"/><at:i18n at:key="plan.broken" at:rawxhtml="true"/><at:i18n at:key="plan.goals.heading"/></p>"#,
    );
    let keys = keys(&template).unwrap();
    assert_eq!(keys.len(), 5);
    assert!(ask_words(&keys).starts_with(r#"<p><at:i18n at:key="plan.goals.heading"/></p><p>"#));

    let said = [
        "Doelen & <meer>",
        "plan.next-steps.placeholder2",
        "Purpose:",
        "<em>x</em>",
        "<p>R&D a < b",
    ];
    let blocks =
        said.map(|text| json!({"type": "paragraph", "content": [{"type": "text", "text": text}]}));
    let words = heard(&keys, &json!({"type": "doc", "content": blocks})).unwrap();
    assert_eq!(words.len(), 3);
    let words: Vec<_> = words
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    assert_eq!(
        filled(&template, &[], &words),
        "<h2>Doelen &amp; &lt;meer&gt;</h2><p>Next stepsPurpose:<em>x</em>R&amp;D a &lt; bDoelen &amp; &lt;meer&gt;</p>"
    );
    // An answer with another number of paragraphs would give each key the words of its neighbour.
    assert!(heard(&keys, &json!({"type": "doc", "content": []})).is_none());
}

#[test]
fn emoji_and_comments() {
    let template = from_storage(
        r#"<p><!-- <br /> --><ac:emoticon ac:emoji-fallback="\uD83D\uDC69&zwj;\uD83D\uDCBB" /><ac:emoticon ac:emoji-fallback="\uD83D" /><ac:emoticon ac:emoji-fallback="✏" /><ac:emoticon ac:emoji-fallback = '\uD83D\uDCCB' /></p>"#,
    );
    assert_eq!(
        filled(&template, &[], &[]),
        r#"<p><ac:emoticon ac:emoji-fallback="👩‍💻" /><ac:emoticon ac:emoji-fallback="\uD83D" /><ac:emoticon ac:emoji-fallback="✏" /><ac:emoticon ac:emoji-fallback = '📋' /></p>"#
    );
}

#[test]
fn one_broken_template() {
    let one = |id: &str, storage: Value| {
        json!({"templateId": id, "name": "onboarding.using-the-editor.template.name", "templateType": "blueprint",
            "description": "plan.blueprint.content.template.description",
            "labels": [{"prefix": "global", "name": "c13"}], "body": {"storage": {"value": storage}}})
    };
    let json = json!({"results": [one("1", json!("<p>open")), one("2", Value::Null), one("3", json!("<p>ok</p>"))]});
    let listed = read(&json).unwrap();
    assert_eq!(listed.unreadable, 2);
    let [template] = &listed.templates[..] else {
        panic!()
    };
    assert_eq!(template.name, "Using the editor");
    assert_eq!(template.about, "");
    assert_eq!(template.labels, ["c13"]);
    assert_eq!(template.from, From::Blueprint);
    assert_eq!(read(&json!({"message": "no"})), None);
}

/// As it came from the test site. Confluence writes accents and dashes as entities, also in an attribute.
#[test]
fn recorded_own_template() {
    let json: Value = serde_json::from_str(
        r##"{"results": [{"templateId": "362266", "name": "C13.accents", "description": "c13.example", "space": {"id": 98318, "key": "C01"}, "labels": [{"prefix": "global", "name": "c13", "id": "362276", "label": "c13"}], "templateType": "page", "editorVersion": "v2", "body": {"storage": {"value": "<at:declarations><at:string at:name=\"caf&eacute; x\" /><at:textarea at:columns=\"100\" at:name=\"doel &ndash; R&amp;D\" at:rows=\"5\" /><at:list at:name=\"team\"><at:option at:value=\"&eacute;&eacute;n twee &ndash; R&amp;D\" /><at:option at:value=\"b\" /></at:list></at:declarations><p><at:var at:name=\"caf&eacute; x\" />, <at:var at:name=\"team\" /></p><p><at:var at:name=\"doel &ndash; R&amp;D\" /> <ac:placeholder>Schrijf hier &eacute;&eacute;n zin</ac:placeholder></p>", "representation": "storage", "embeddedContent": []}}}]}"##,
    )
    .unwrap();
    let template = read(&json).unwrap().templates.remove(0);
    // Someone wrote these, so they are no keys of Confluence.
    assert_eq!(template.name, "C13.accents");
    assert_eq!(template.about, "c13.example");
    assert_eq!(template.labels, ["c13"]);
    assert_eq!(template.from, From::Space("98318".into()));
    let variable = |name: &str, kind| Variable {
        name: name.into(),
        kind,
    };
    let options = vec!["één twee – R&D".into(), "b".into()];
    assert_eq!(
        template.variables,
        [
            variable("café x", Kind::Line),
            variable("team", Kind::Choice(options)),
            variable("doel – R&D", Kind::Lines),
        ]
    );
    assert_eq!(
        filled(&template, &[("café x", "Kim"), ("doel – R&D", "a\nb")], &[]),
        "<p>Kim, één twee – R&amp;D</p><p>a<br/>b <ac:placeholder>Schrijf hier &eacute;&eacute;n zin</ac:placeholder></p>"
    );
}

/// The table of `quick-xml` has another character for a quarter of the names, such as `;` for `&alpha;`.
#[test]
fn every_kind_of_entity() {
    let template = from_storage(
        r#"<at:declarations><at:string at:name="&alpha;" /><at:string at:name="&beta;" /><at:list at:name="l"><at:option at:value="&Delta; budget &#945;&#x3b2; &lt;&nosuch; & Q&amp;A" /><at:option at:value="Milo&scaron;" /></at:list></at:declarations><p><at:var at:name="&alpha;" /><at:var at:name="&beta;" /><at:var at:name="l" /></p>"#,
    );
    let names: Vec<_> = template
        .variables
        .iter()
        .map(|one| one.name.as_str())
        .collect();
    assert_eq!(names, ["α", "β", "l"]);
    let options = ["Δ budget αβ <&nosuch; & Q&A", "Miloš"].map(String::from);
    assert_eq!(template.variables[2].kind, Kind::Choice(options.into()));
    assert_eq!(
        filled(&template, &[("α", "1"), ("β", "2"), ("l", "Miloš")], &[]),
        "<p>12Miloš</p>"
    );
}

/// The conversion takes a line break out of an instruction, and what is around it would stick together.
#[test]
fn plain_in_an_instruction() {
    let template = from_storage(&format!(
        r#"{DECLARED}<p><ac:placeholder>Ask <at:var at:name="long" /></ac:placeholder></p>"#
    ));
    assert_eq!(
        filled(&template, &[("long", "a\nb")], &[]),
        "<p><ac:placeholder>Ask a b</ac:placeholder></p>"
    );
}

#[test]
fn list_without_a_name() {
    let template = from_storage(
        r#"<at:declarations><at:list at:name="team"><at:option at:value="a" /></at:list><at:list><at:option at:value="b" /></at:list></at:declarations><p><at:var at:name="team" /></p>"#,
    );
    assert_eq!(template.variables[0].kind, Kind::Choice(vec!["a".into()]));
}

#[test]
fn title_of_a_button() {
    assert_eq!(
        title(
            "Notes @currentDate @spaceName (@spaceKey) @me é@",
            day(),
            "Plan @spaceKey",
            "C01"
        ),
        "Notes 2026-12-07 Plan @spaceKey (C01) @me é@"
    );
}
