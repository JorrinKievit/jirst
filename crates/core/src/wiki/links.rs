//! Addresses of Confluence: what they go to, how to make them, and whether the words of a link
//! tell the truth about where it goes.

use base64::{Engine, prelude::BASE64_STANDARD};
use chrono::NaiveDate;
use serde_json::Value;
use url::{Url, form_urlencoded};

use super::{Content, Kind, Life};
use crate::{edits::is_new, permalink::SiteLink, site::SiteUrl};

/// What an address on our own site goes to. The caller has checked the site.
pub(crate) fn read(link: &Url) -> SiteLink {
    let query = |name: &str| {
        let mut pairs = link.query_pairs().filter(|(it, _)| it == name);
        pairs.next().map(|(_, value)| value.into_owned())
    };
    let number = |name: &str| as_id(&query(name)?);
    let comment = number("focusedCommentId");
    let anchor = link.fragment().map(|it| decode(it, false));
    let anchor = anchor.filter(|it| !it.is_empty());
    // Old addresses of a comment say it twice.
    let anchor = anchor.filter(|it| comment.is_none_or(|id| *it != format!("comment-{id}")));

    let parts = link.path().split('/').filter(|it| !it.is_empty());
    let parts: Vec<String> = parts.map(|it| decode(it, true)).collect();
    let parts: Vec<&str> = parts.iter().map(|it| &**it).collect();
    let ["wiki", parts @ ..] = &parts[..] else {
        return SiteLink::Other;
    };
    let content = |id: Option<u64>, kind: Option<Kind>| {
        id.map(|id| SiteLink::Content {
            id,
            kind,
            anchor: anchor.clone(),
            comment,
            version: number("pageVersion"),
        })
    };
    let space = |key: &str| {
        is_key(key).then(|| SiteLink::WikiSpace {
            key: key.into(),
            anchor: anchor.clone(),
            comment,
        })
    };
    let by_title = |space: &str, title: &str, posted: Option<NaiveDate>| {
        let title = title.trim();
        (is_key(space) && !title.is_empty()).then(|| SiteLink::ByTitle {
            space: space.into(),
            title: title.into(),
            posted,
            anchor: anchor.clone(),
            comment,
        })
    };
    let found = match *parts {
        // Also `/pages/edit-v2/123`.
        ["spaces", _, "pages", id, ..] if as_id(id).is_some() => {
            content(as_id(id), Some(Kind::Page))
        }
        ["spaces", _, "pages", how, id, ..] if !is_number(how) => {
            content(as_id(id), Some(Kind::Page))
        }
        ["spaces", _, "blog", "edit-v2", id, ..] => content(as_id(id), Some(Kind::Blog)),
        ["spaces", _, "blog", year, month, day, id, ..] if date(year, month, day).is_some() => {
            content(as_id(id), Some(Kind::Blog))
        }
        ["spaces", _, "folder", id, ..] => content(as_id(id), Some(Kind::Folder)),
        ["spaces", _, "database", id, ..] => content(as_id(id), Some(Kind::Database)),
        ["spaces", _, "whiteboard", id, ..] => content(as_id(id), Some(Kind::Whiteboard)),
        ["spaces", _, "embed", id, ..] => content(as_id(id), Some(Kind::Link)),
        ["spaces", "viewspace.action"] => query("key").and_then(|key| space(&key)),
        ["spaces", key] | ["spaces", key, "overview"] | ["display", key] => space(key),
        ["spaces", key, "blog"] => is_key(key).then(|| SiteLink::WikiBlog { key: key.into() }),
        ["people", id] => Some(SiteLink::Person(id.into())),
        ["pages", "viewpage.action"] => {
            match (query("pageId"), query("spaceKey"), query("title")) {
                (Some(id), ..) => content(as_id(&id), None),
                (None, Some(space), Some(title)) => by_title(&space, &title, None),
                _ => None,
            }
        }
        ["pages", "resumedraft.action"] => content(number("draftId"), None),
        ["display", space, title] => by_title(space, title, None),
        ["display", space, year, month, day, title] => {
            date(year, month, day).and_then(|posted| by_title(space, title, Some(posted)))
        }
        ["x", code] => content(in_short_link(code), None),
        _ => None,
    };
    found.unwrap_or(SiteLink::Other)
}

/// The address of a content, in the space with this key. `None` when it has none: Confluence
/// doesn't know it yet, or gives its kind no address.
pub fn link_to(
    site: &SiteUrl,
    space: &str,
    content: &Content,
    anchor: Option<&str>,
    comment: Option<u64>,
) -> Option<Url> {
    if is_new(content.id) {
        return None;
    }
    let id = content.id.to_string();
    let place = match (content.kind, content.status) {
        (Kind::Page | Kind::Blog, Life::Draft) => Err(("resumedraft.action", "draftId")),
        // Its own address has a day in it, in a time zone that we don't know. This one goes there.
        (Kind::Blog, _) => Err(("viewpage.action", "pageId")),
        (Kind::Page, _) => Ok("pages"),
        (Kind::Folder, _) => Ok("folder"),
        (Kind::Whiteboard, _) => Ok("whiteboard"),
        (Kind::Database, _) => Ok("database"),
        (Kind::Link, _) => Ok("embed"),
        (Kind::Slides, _) => return None,
    };
    let mut url = Url::parse(&site.to_string()).ok()?;
    match place {
        Ok(place) => {
            let mut path = url.path_segments_mut().ok()?;
            path.extend(["wiki", "spaces", space, place, &id]);
            // Only for who reads it. Without signs, as in Confluence, because a title can be `..`.
            let words = content.title.split(|it: char| !it.is_alphanumeric());
            let words: Vec<&str> = words.filter(|it| !it.is_empty()).collect();
            if content.kind == Kind::Page && !words.is_empty() {
                path.push(&words.join("+"));
            }
        }
        Err((page, name)) => {
            url.set_path(&format!("/wiki/pages/{page}"));
            url.query_pairs_mut().append_pair(name, &id);
        }
    }
    if let Some(comment) = comment {
        let comment = comment.to_string();
        url.query_pairs_mut()
            .append_pair("focusedCommentId", &comment);
    }
    url.set_fragment(anchor.map(|it| it.replace('%', "%25")).as_deref());
    Some(url)
}

/// The address of a part of the page itself. Of one with a space in its name Confluence keeps only
/// the `#`.
pub fn to_part(name: &str) -> String {
    format!("#{}", name.replace('%', "%25").replace(' ', "%20"))
}

/// The name of the part that an address on this page goes to: `#name`, or that of the page itself.
pub fn part_of(url: &str, page: u64, site: &SiteUrl) -> Option<String> {
    if let Some(name) = url.strip_prefix('#') {
        return Some(decode(name, false));
    }
    match crate::permalink::read(url, site) {
        SiteLink::Content {
            id,
            anchor,
            comment: None,
            ..
        } if id == page => anchor,
        _ => None,
    }
}

/// The address of a page by its title, which can still have to be made.
pub fn by_title(site: &SiteUrl, space: &str, title: &str) -> Option<Url> {
    let mut url = Url::parse(&site.to_string()).ok()?;
    url.set_path("/wiki/pages/viewpage.action");
    url.query_pairs_mut()
        .append_pair("spaceKey", space)
        .append_pair("title", title);
    Some(url)
}

/// Gives the links in a text that only work inside Confluence their whole address: `#name` on the page
/// itself, whose address is `page`, and `/wiki/…` on the site.
pub fn make_whole(doc: &mut Value, page: &Url, site: &SiteUrl) {
    change_links(doc, &|short| {
        let is_path = short.starts_with('/') && !short.starts_with("//");
        match short.strip_prefix('#') {
            Some(name) if !name.is_empty() => {
                let mut url = page.clone();
                url.set_fragment(Some(name));
                Some(url.to_string())
            }
            _ => is_path.then(|| format!("{site}{short}")),
        }
    });
}

/// Gives links and cards in a text another address, where `to` has one. Whether there was any.
pub fn change_links(doc: &mut Value, to: &dyn Fn(&str) -> Option<String>) -> bool {
    let mut has_changed = false;
    let mut whole = |link: &mut Value| {
        if let Some(new) = link.as_str().and_then(to) {
            *link = new.into();
            has_changed = true;
        }
    };
    // Without going into itself, because a text can be deeper than the stack.
    let mut left = vec![doc];
    while let Some(node) = left.pop() {
        let Value::Object(node) = node else { continue };
        for (name, value) in node.iter_mut() {
            match (&**name, value) {
                ("content", Value::Array(all)) => left.extend(all),
                ("marks", Value::Array(all)) => {
                    let links = all.iter_mut().filter(|it| it["type"] == "link");
                    links.for_each(|it| whole(&mut it["attrs"]["href"]));
                }
                ("attrs", Value::Object(attrs)) => {
                    attrs.get_mut("url").into_iter().for_each(&mut whole);
                }
                _ => {}
            }
        }
    }
    has_changed
}

/// A link in a text, or what a macro takes from another page.
#[derive(Clone, PartialEq)]
#[cfg_attr(test, derive(Debug))]
pub enum InText {
    /// The address as it is in the text, and the words that go there. A card has none.
    Address { url: String, words: String },
    /// The page that an include or excerpt shows: `Title`, `KEY:Title`, or `/2026/12/27/Title` for a
    /// blog post.
    Shows(String),
}

/// The macros that show a part of another page.
pub(in crate::wiki) const SHOW_A_PAGE: [&str; 2] = ["include", "excerpt-include"];

/// Every link in a text, from top to bottom. Pieces side by side with the same address are one
/// link, because words with other marks are pieces of their own.
pub fn in_text(doc: &Value) -> Vec<InText> {
    let mut all: Vec<InText> = Vec::new();
    // Without going into itself, because a text can be deeper than the stack.
    // With whether a piece stands right behind one with this link.
    let mut left: Vec<(&Value, bool)> = vec![(doc, false)];
    while let Some((node, goes_on)) = left.pop() {
        let attrs = &node["attrs"];
        if let Some(url) = link_on(node) {
            let more = node["text"].as_str().unwrap_or_default();
            match all.last_mut() {
                Some(InText::Address { words, .. }) if goes_on => words.push_str(more),
                _ => all.push(InText::Address {
                    url: url.into(),
                    words: more.into(),
                }),
            }
        }
        let card = ["inlineCard", "blockCard", "embedCard"];
        if card.iter().any(|it| node["type"] == *it)
            && let Some(url) = attrs["url"].as_str()
        {
            all.push(InText::Address {
                url: url.into(),
                words: String::new(),
            });
        }
        if attrs["extensionType"] == super::macros::CORE
            && SHOW_A_PAGE.iter().any(|it| attrs["extensionKey"] == *it)
            && let Some(page) = attrs["parameters"]["macroParams"][""]["value"].as_str()
            && !page.trim().is_empty()
        {
            all.push(InText::Shows(named(page).into_owned()));
        }
        let inside = node["content"].as_array().map_or(&[][..], Vec::as_slice);
        left.extend(inside.iter().enumerate().rev().map(|(at, it)| {
            let link = link_on(it);
            let before = at.checked_sub(1).and_then(|at| link_on(&inside[at]));
            (it, link.is_some() && link == before)
        }));
    }
    all
}

fn link_on(node: &Value) -> Option<&str> {
    let marks = node["marks"].as_array().into_iter().flatten();
    let mut links = marks.filter(|it| it["type"] == "link");
    links.find_map(|it| it["attrs"]["href"].as_str())
}

/// A page as an old text can have it: `<ri:page ri:space-key="HR" ri:content-title="Leave" />`.
pub(crate) fn named(text: &str) -> std::borrow::Cow<'_, str> {
    let text = text.trim();
    if !text.contains("<ri:") {
        return text.into();
    }
    let attribute = |name: &str| {
        let start = text.find(&format!("ri:{name}=\""))? + name.len() + 5;
        let value = &text[start..];
        let value = &value[..value.find('"')?];
        let signs = [
            ("&quot;", "\""),
            ("&lt;", "<"),
            ("&gt;", ">"),
            ("&#39;", "'"),
        ];
        let value = signs
            .iter()
            .fold(value.to_string(), |it, (code, sign)| it.replace(code, sign));
        Some(value.replace("&amp;", "&"))
    };
    let title = attribute("content-title").unwrap_or_default();
    match (attribute("posting-day"), attribute("space-key")) {
        (Some(day), _) => format!("/{day}/{title}").into(),
        (None, Some(key)) => format!("{key}:{title}").into(),
        _ => title.into(),
    }
}

/// `KEY:Title` taken apart. A title can have a colon in it too.
pub(crate) fn with_key(page: &str) -> Option<(&str, &str)> {
    let (key, title) = page.split_once(':')?;
    let (key, title) = (key.trim(), title.trim());
    (is_key(key) && !title.is_empty()).then_some((key, title))
}

/// The day and title of a blog post in a macro.
pub(crate) fn posted(page: &str) -> Option<(NaiveDate, &str)> {
    let mut parts = page.strip_prefix('/')?.splitn(4, '/');
    let day = date(parts.next()?, parts.next()?, parts.next()?)?;
    Some((day, parts.next()?))
}

/// The id in the code of `/wiki/x/<code>`: its eight bytes in base64, lowest first, without the
/// zeroes at the end. So nobody has to be asked where a short link goes.
fn in_short_link(code: &str) -> Option<u64> {
    if code.is_empty() || code.len() > 11 {
        return None;
    }
    let code = code.replace('-', "/").replace('_', "+");
    let bytes = BASE64_STANDARD.decode(format!("{code:A<11}=")).ok()?;
    real_id(u64::from_le_bytes(bytes.try_into().ok()?))
}

fn as_id(text: &str) -> Option<u64> {
    let id = text.parse().ok().filter(|_| is_number(text));
    id.and_then(real_id)
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|it| it.is_ascii_digit())
}

/// Not a temporary one, which only Jirst knows.
fn real_id(id: u64) -> Option<u64> {
    (id > 0 && id <= i64::MAX as u64 && !is_new(id)).then_some(id)
}

/// The key of a personal space starts with `~`, and can have the name of an account in it.
fn is_key(text: &str) -> bool {
    let is_plain = !text.is_empty() && text.bytes().all(|it| it.is_ascii_alphanumeric());
    is_plain || text.strip_prefix('~').is_some_and(|it| !it.is_empty())
}

fn date(year: &str, month: &str, day: &str) -> Option<NaiveDate> {
    NaiveDate::from_ymd_opt(year.parse().ok()?, month.parse().ok()?, day.parse().ok()?)
}

/// Undoes `%2F` and so on. A `+` is a space in a path of Confluence, and itself behind the `#`.
fn decode(text: &str, plus_is_space: bool) -> String {
    let mut text = text.replace('&', "%26").replace('=', "%3D");
    if !plus_is_space {
        text = text.replace('+', "%2B");
    }
    let mut pairs = form_urlencoded::parse(text.as_bytes());
    pairs
        .next()
        .map_or_else(String::new, |it| it.0.into_owned())
}

/// Where words or an address say that they go.
#[derive(PartialEq)]
enum Goes {
    /// The host, without `www.`.
    To(String),
    Mail(String),
    /// It looks like an address, and made to mislead or wrong.
    Unclear,
}

/// Whether the words of a link don't look like the address of somewhere else. Ask before such a
/// link opens.
pub fn is_honest(words: &str, address: &str) -> bool {
    let words = words.chars().filter(|it| !is_invisible(*it));
    let words: String = words.map(plain_sign).collect();
    let parts = words.split_whitespace().map(|it| {
        let it = it.trim_start_matches(|it: char| !it.is_alphanumeric());
        it.trim_end_matches(|it: char| !it.is_alphanumeric() && it != '/')
    });
    let parts: Vec<&str> = parts.filter(|it| !it.is_empty()).collect();
    let mut shown = parts.iter().filter_map(|it| says(it, parts.len() == 1));
    let goes = goes_to(address);
    shown.all(|it| it != Goes::Unclear && it == goes)
}

/// `None` for a word that isn't an address. A name such as `bank.example` only counts when it's
/// `alone`, because a sentence can be about one.
fn says(word: &str, alone: bool) -> Option<Goes> {
    let word = without_label(word);
    let lower = word.to_ascii_lowercase();
    let is_mail = match lower
        .strip_prefix("mailto:")
        .unwrap_or(&lower)
        .split_once('@')
    {
        Some((name, host)) => !name.contains(['/', ':']) && is_host(host),
        None => false,
    };
    let scheme = lower.split_once("://").map(|it| it.0);
    let has_scheme = lower.starts_with("https:")
        || lower.starts_with("http:")
        || scheme.is_some_and(|it| it.bytes().all(|it| it.is_ascii_alphabetic()));
    let address = if is_mail {
        match lower.starts_with("mailto:") {
            true => word.to_string(),
            false => format!("mailto:{word}"),
        }
    } else if has_scheme {
        word.to_string()
    } else if scheme.is_some() || lower.starts_with("www.") || alone && is_host(host_in(word)) {
        format!("https://{word}")
    } else {
        return None;
    };
    let host = match is_mail {
        true => word.rsplit('@').next().unwrap_or(word),
        false => host_in(&address),
    };
    // What stands before an `@` looks like where it goes, and isn't.
    if has_lookalikes(host) || !is_mail && host.contains('@') {
        return Some(Goes::Unclear);
    }
    Some(goes_to(&address))
}

/// Without what is stuck to the front of an address, such as in `Login:bank.example`. Not every
/// language has a space there.
fn without_label(mut word: &str) -> &str {
    // An address can have another one in it, so only what stands before the first counts.
    let lower = word.to_ascii_lowercase();
    let scheme = ["https://", "http://"].iter();
    let start = scheme.filter_map(|it| lower.find(it)).min();
    let start = start.or_else(|| {
        let at = lower.find("www.")?;
        let before = lower[..at].chars().next_back();
        before
            .is_none_or(|it| !it.is_ascii_alphanumeric())
            .then_some(at)
    });
    if let Some(start) = start
        && !is_host(host_in(&word[..start]))
    {
        return &word[start..];
    }
    while let Some((label, rest)) = word.split_once(':') {
        let is_scheme = ["https", "http", "mailto"]
            .iter()
            .any(|it| label.eq_ignore_ascii_case(it));
        let is_port = rest.starts_with(|it: char| it.is_ascii_digit());
        if is_scheme
            || is_port
            || rest.is_empty()
            || rest.starts_with('/')
            || is_host(host_in(label))
        {
            break;
        }
        word = rest;
    }
    word
}

fn goes_to(address: &str) -> Goes {
    let Ok(url) = Url::parse(address) else {
        return Goes::Unclear;
    };
    if url.scheme() == "mailto" {
        return Goes::Mail(decode(url.path(), false).to_lowercase());
    }
    url.host_str().map_or(Goes::Unclear, |host| {
        let host = host.trim_end_matches('.');
        Goes::To(host.strip_prefix("www.").unwrap_or(host).into())
    })
}

/// The part of an address that people read as the host, as it's written.
fn host_in(address: &str) -> &str {
    let rest = address
        .split_once(':')
        .filter(|it| !it.0.contains(['/', '.']) && it.1.starts_with(['/', '\\']));
    let rest = rest.map_or(address, |it| it.1.trim_start_matches(['/', '\\']));
    rest.split(['/', '\\', '?', '#']).next().unwrap_or(rest)
}

/// What names of files end with, and no site does. Such as `.md` can be both, so it isn't here.
const FILES: [&str; 41] = [
    "bat", "cfg", "conf", "css", "csv", "doc", "docx", "eml", "exe", "gif", "htm", "html", "ini",
    "jpeg", "jpg", "js", "json", "jsx", "log", "msg", "odp", "ods", "odt", "pdf", "php", "png",
    "ppt", "pptx", "rtf", "sql", "svg", "toml", "ts", "tsx", "txt", "webp", "xls", "xlsx", "xml",
    "yaml", "yml",
];

/// Whether a word looks like the name of a site.
fn is_host(text: &str) -> bool {
    let text = text.to_lowercase();
    let text = text.split(':').next().unwrap_or_default();
    let labels: Vec<&str> = text.trim_end_matches('.').split('.').collect();
    let is_part = |it: char| it.is_alphanumeric() || it == '-' || it == '_' || is_lookalike(it);
    if labels
        .iter()
        .any(|it| it.is_empty() || !it.chars().all(is_part))
    {
        return false;
    }
    let is_number = |it: &&str| it.bytes().all(|it| it.is_ascii_digit());
    match labels[..] {
        [] | [_] => false,
        [_, _, _, _] if labels.iter().all(is_number) => true,
        [.., last] => {
            let is_name = last.chars().count() > 1 && last.chars().all(char::is_alphabetic);
            last.starts_with("xn--") || is_name && !FILES.contains(&last)
        }
    }
}

/// Whether a part of a host reads as plain letters and isn't, such as "bank" with a Russian "а".
fn has_lookalikes(host: &str) -> bool {
    host.split('.').any(|label| {
        let mut letters = label.chars().filter(|it| !it.is_ascii()).peekable();
        letters.peek().is_some() && letters.all(is_lookalike)
    })
}

// ponytail: the letters that are used for this most, not the 6,000 of Unicode. A crate with that
// list is the next step when this misses one that people meet.
fn is_lookalike(letter: char) -> bool {
    // Russian and its neighbours, Greek, then others.
    let letters = "асеорхуіјѕһԁԛԝӏАВСЕНІЈКМОРЅТХ\
        οανρικυΑΒΕΖΗΙΚΜΝΟΡΤΥΧ\
        ıɑɡℓ∕⁄";
    letters.contains(letter)
}

/// Unicode's list of what isn't drawn (Default_Ignorable_Code_Point).
fn is_invisible(letter: char) -> bool {
    matches!(letter, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}'..='\u{1160}'
        | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}'
        | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}'
        | '\u{fe00}'..='\u{fe0f}' | '\u{feff}' | '\u{ffa0}' | '\u{fff0}'..='\u{fff8}'
        | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}' | '\u{e0000}'..='\u{e0fff}')
}

/// The plain one for a sign that is wider or stands lower.
fn plain_sign(letter: char) -> char {
    match letter {
        '\u{3002}' | '\u{ff0e}' | '\u{ff61}' | '\u{2024}' => '.',
        '\u{ff1a}' => ':',
        '\u{ff0f}' => '/',
        '\u{ff20}' => '@',
        _ => letter,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::permalink;

    const SITE: &str = "https://example.atlassian.net";

    #[test]
    fn whole_addresses() {
        let link = |href: &str| json!({"type": "link", "attrs": {"href": href}});
        let doc = |one: &str, two: &str, three: &str| {
            json!({"type": "doc", "content": [
                {"type": "panel", "content": [{"type": "paragraph", "content": [
                    {"type": "text", "text": "a", "marks": [{"type": "strong"}, link(one)]},
                    {"type": "inlineCard", "attrs": {"url": two}}]}]},
                {"type": "text", "text": "b", "marks": [link(three)]}]})
        };
        let mut text = doc("#My-plan", "/wiki/spaces/HR", "https://x.example/#a");
        let page = Url::parse(&format!("{SITE}/wiki/pages/viewpage.action?pageId=7")).unwrap();
        make_whole(&mut text, &page, &site());
        let own = format!("{page}#My-plan");
        let whole = doc(
            &own,
            &format!("{SITE}/wiki/spaces/HR"),
            "https://x.example/#a",
        );
        assert_eq!(text, whole);
        // Another site can start with two of them.
        let mut text = doc("//x.example", "#", "mailto:a@b.example");
        make_whole(&mut text, &page, &site());
        assert_eq!(text, doc("//x.example", "#", "mailto:a@b.example"));
    }

    fn site() -> SiteUrl {
        SiteUrl::parse(SITE).unwrap()
    }

    fn at(path: &str) -> SiteLink {
        permalink::read(&format!("{SITE}/wiki{path}"), &site())
    }

    fn content(id: u64, kind: Option<Kind>) -> SiteLink {
        SiteLink::Content {
            id,
            kind,
            anchor: None,
            comment: None,
            version: None,
        }
    }

    fn by_title(title: &str, day: Option<u32>) -> SiteLink {
        SiteLink::ByTitle {
            space: "HR".into(),
            title: title.into(),
            posted: day.map(|day| NaiveDate::from_ymd_opt(2026, 12, day).unwrap()),
            anchor: None,
            comment: None,
        }
    }

    fn space(key: &str) -> SiteLink {
        SiteLink::WikiSpace {
            key: key.into(),
            anchor: None,
            comment: None,
        }
    }

    #[test]
    fn addresses() {
        for (path, to) in [
            (
                "/spaces/HR/pages/123/A+title",
                content(123, Some(Kind::Page)),
            ),
            ("/spaces/~702/pages/123", content(123, Some(Kind::Page))),
            (
                "/spaces/HR/pages/edit-v2/123",
                content(123, Some(Kind::Page)),
            ),
            ("/spaces/HR/pages/123/2026", content(123, Some(Kind::Page))),
            (
                "/spaces/HR/blog/2026/12/27/123/News",
                content(123, Some(Kind::Blog)),
            ),
            ("/spaces/HR/folder/123", content(123, Some(Kind::Folder))),
            (
                "/spaces/HR/database/123?x=1",
                content(123, Some(Kind::Database)),
            ),
            (
                "/spaces/HR/whiteboard/123/Plan",
                content(123, Some(Kind::Whiteboard)),
            ),
            ("/spaces/HR/embed/123", content(123, Some(Kind::Link))),
            ("/spaces/HR", space("HR")),
            ("/spaces/HR/overview", space("HR")),
            ("/spaces/%7E702/overview", space("~702")),
            ("/spaces/HR/blog", SiteLink::WikiBlog { key: "HR".into() }),
            ("/spaces/HR/blog/2026/12/27", SiteLink::Other),
            ("/spaces/HR/blog/2026/13/27/123", SiteLink::Other),
            (
                "/people/712020:ab-1",
                SiteLink::Person("712020:ab-1".into()),
            ),
            (
                "/people/712020%3Aab-1?ref=x",
                SiteLink::Person("712020:ab-1".into()),
            ),
            ("/people", SiteLink::Other),
            ("/spaces/HR/calendars", SiteLink::Other),
            ("/spaces/HR/pages", SiteLink::Other),
            ("/spaces", SiteLink::Other),
            ("/external/123", SiteLink::Other),
            ("", SiteLink::Other),
            // The id of new work here, and numbers that are too large.
            ("/spaces/HR/pages/9223372036854775807", SiteLink::Other),
            ("/spaces/HR/pages/18446744073709551615", SiteLink::Other),
            ("/spaces/HR/pages/99999999999999999999999", SiteLink::Other),
            ("/spaces/HR/pages/0", SiteLink::Other),
            ("/spaces/HR/pages/9223372036854775807/2026", SiteLink::Other),
            (
                "/spaces/HR/blog/edit-v2/123",
                content(123, Some(Kind::Blog)),
            ),
        ] {
            assert_eq!(at(path), to, "{path}");
        }
    }

    #[test]
    fn old_addresses() {
        for (path, to) in [
            ("/pages/viewpage.action?pageId=123", content(123, None)),
            ("/pages/viewpage.action?pageId=1/../2", SiteLink::Other),
            (
                "/pages/viewpage.action?spaceKey=HR&title=My+plan",
                by_title("My plan", None),
            ),
            ("/pages/viewpage.action?title=My+plan", SiteLink::Other),
            (
                "/pages/resumedraft.action?draftId=123&draftShareId=a-b",
                content(123, None),
            ),
            ("/display/HR/My+plan", by_title("My plan", None)),
            (
                "/display/HR/2026/12/27/My+plan",
                by_title("My plan", Some(27)),
            ),
            ("/display/HR/2026/12/27", SiteLink::Other),
            ("/display/HR/2026/02/30/My+plan", SiteLink::Other),
            ("/display/HR", space("HR")),
            ("/spaces/viewspace.action?key=HR", space("HR")),
            ("/spaces/viewspace.action", SiteLink::Other),
            ("/display/HR/+", SiteLink::Other),
        ] {
            assert_eq!(at(path), to, "{path}");
        }
    }

    #[test]
    fn a_place_in_a_page() {
        let place = |link: SiteLink| match link {
            SiteLink::Content {
                anchor,
                comment,
                version,
                ..
            } => (anchor, comment, version),
            SiteLink::ByTitle {
                anchor, comment, ..
            }
            | SiteLink::WikiSpace {
                anchor, comment, ..
            } => (anchor, comment, None),
            _ => panic!(),
        };
        let page = "/spaces/HR/pages/1/Plan";
        for (path, anchor, comment, version) in [
            (format!("{page}#My-plan.1"), Some("My-plan.1"), None, None),
            (
                format!("{page}#a+b%20c%2Bd&e=f"),
                Some("a+b c+d&e=f"),
                None,
                None,
            ),
            (format!("{page}#%C3%89clair"), Some("Éclair"), None, None),
            (format!("{page}#"), None, None, None),
            (format!("{page}?focusedCommentId=5"), None, Some(5), None),
            (
                format!("{page}?focusedCommentId=5#comment-5"),
                None,
                Some(5),
                None,
            ),
            // A heading can say that.
            (format!("{page}#comment-5"), Some("comment-5"), None, None),
            (format!("{page}?focusedCommentId=x"), None, None, None),
            (format!("{page}?pageVersion=3"), None, None, Some(3)),
            ("/display/HR/Plan#x".into(), Some("x"), None, None),
            (
                "/spaces/HR/overview?focusedCommentId=5".into(),
                None,
                Some(5),
                None,
            ),
        ] {
            let expected = (anchor.map(String::from), comment, version);
            assert_eq!(place(at(&path)), expected, "{path}");
        }
    }

    /// Codes of pages, a blog post and a larger id, as Confluence gave them.
    #[test]
    fn short_links() {
        for (code, id) in [
            ("TocF", 362318),
            ("-QYB", 67325),
            ("FAcB", 67348),
            ("cwMB", 66419),
            ("AYDPDg", 248479745),
        ] {
            assert_eq!(at(&format!("/x/{code}")), content(id, None), "{code}");
        }
        for code in [
            "",
            "A",
            "TocFTocFTocFTocF",
            "é",
            "To*F",
            "__________8",
            "TocF/x",
        ] {
            assert_eq!(at(&format!("/x/{code}")), SiteLink::Other, "{code}");
        }
    }

    /// Nothing is asked, so no answer can send us to another site.
    #[test]
    fn short_link_elsewhere() {
        for url in [
            "https://other.atlassian.net/wiki/x/TocF",
            "https://example.atlassian.net.evil.example/wiki/x/TocF",
            "https://example.atlassian.net@evil.example/wiki/x/TocF",
            "https://example.atlassian.net:8443/wiki/x/TocF",
        ] {
            assert_eq!(permalink::read(url, &site()), SiteLink::Other, "{url}");
        }
    }

    #[test]
    fn parts_of_a_page() {
        let site = SiteUrl::parse("x.atlassian.net").unwrap();
        for name in ["prices", "my place", "100% sure", "a%20b", "Prüfung"] {
            let url = to_part(name);
            assert!(!url.contains(' '), "{url}");
            assert_eq!(part_of(&url, 5, &site).as_deref(), Some(name));
        }
        let own = "https://x.atlassian.net/wiki/spaces/HR/pages/5/Title#my%20place";
        assert_eq!(part_of(own, 5, &site).as_deref(), Some("my place"));
        assert_eq!(part_of(own, 6, &site), None);
        assert_eq!(part_of("https://example.com/#x", 5, &site), None);
    }

    #[test]
    fn plus_and_percent() {
        for (path, title) in [
            ("a+b", "a b"),
            ("a%20b", "a b"),
            ("a%2Bb", "a+b"),
            ("a%2Fb", "a/b"),
            ("a%252Fb", "a%2Fb"),
            ("100%+done", "100% done"),
            ("a&b=c", "a&b=c"),
            ("%23+%3F", "# ?"),
        ] {
            assert_eq!(
                at(&format!("/display/HR/{path}")),
                by_title(title, None),
                "{path}"
            );
        }
    }

    #[test]
    fn chinese_title() {
        let title = "项目 计划";
        for path in ["项目+计划", "%E9%A1%B9%E7%9B%AE+%E8%AE%A1%E5%88%92"] {
            assert_eq!(at(&format!("/display/HR/{path}")), by_title(title, None));
        }
        let page = some(Kind::Page, title);
        let link = link_to(&site(), "HR", &page, None, None).unwrap();
        let expected = "/wiki/spaces/HR/pages/7/%E9%A1%B9%E7%9B%AE+%E8%AE%A1%E5%88%92";
        assert_eq!(link.path(), expected);
    }

    fn some(kind: Kind, title: &str) -> Content {
        Content {
            id: 7,
            kind,
            space: 1,
            parent: None,
            position: None,
            title: title.into(),
            status: Life::Current,
            version: None,
            live: false,
            made: None,
            made_by: None,
            owner: None,
            changed_by: None,
            extras: None,
            limits: None,
            contributed: None,
            operations: None,
        }
    }

    #[test]
    fn there_and_back() {
        let anchors = [
            None,
            Some("My-plan.1"),
            Some("100%25 of a+b & c=d/#2 é 计划"),
        ];
        let long = "计划 ".repeat(120);
        for kind in Kind::ALL {
            for title in ["Plan", "..", "", "a/b?c#d%2F+e", &long] {
                for (anchor, comment) in anchors
                    .into_iter()
                    .flat_map(|it| [(it, None), (it, Some(5))])
                {
                    for status in Life::ALL {
                        let mut from = some(kind, title);
                        from.status = status;
                        let Some(link) = link_to(&site(), "~702:a.b", &from, anchor, comment)
                        else {
                            assert_eq!(kind, Kind::Slides);
                            continue;
                        };
                        let SiteLink::Content {
                            id,
                            kind: read,
                            anchor: place,
                            comment: about,
                            version,
                        } = permalink::read(link.as_str(), &site())
                        else {
                            panic!("{link}");
                        };
                        assert_eq!((id, about, version), (7, comment, None), "{link}");
                        assert_eq!(place.as_deref(), anchor, "{link}");
                        assert!(read.is_none_or(|it| it == kind), "{link}");
                    }
                }
            }
        }
    }

    #[test]
    fn address_of_a_draft() {
        for kind in [Kind::Page, Kind::Blog] {
            let mut draft = some(kind, "Plan");
            draft.status = Life::Draft;
            let link = link_to(&site(), "HR", &draft, None, None).unwrap();
            let expected = format!("{SITE}/wiki/pages/resumedraft.action?draftId=7");
            assert_eq!(link.as_str(), expected);
        }
    }

    #[test]
    fn no_address_yet() {
        let mut page = some(Kind::Page, "Plan");
        page.id = i64::MAX as u64;
        assert!(link_to(&site(), "HR", &page, None, None).is_none());
    }

    #[test]
    fn false_link() {
        let evil = "https://evil.example/x";
        for (words, address) in [
            ("https://bank.example", evil),
            ("bank.example", evil),
            ("bank.example/login", evil),
            ("www.bank.example", evil),
            ("HTTPS://BANK.EXAMPLE", evil),
            ("Go to https://bank.example.", evil),
            ("(www.bank.example)", evil),
            ("https:bank.example", evil),
            ("bank。example", evil),
            ("bank.\u{200b}example", evil),
            ("bank.\u{34f}example", evil),
            ("bank.\u{fe0f}example", evil),
            ("bank.\u{61c}example", evil),
            ("www.\u{180e}bank.example", evil),
            // Signs that are wider than the plain ones.
            ("https\u{ff1a}//bank.example", evil),
            ("https\u{ff1a}\u{ff0f}\u{ff0f}bank.example", evil),
            ("Go to www\u{3002}bank.example", evil),
            ("kim\u{ff20}bank.example", evil),
            // Something stuck to the address.
            ("Login:bank.example", evil),
            ("bank.example:login", evil),
            ("bank.example:443", evil),
            ("Your site:www.bank.example", evil),
            ("Mail:kim@bank.example", evil),
            ("请看https://bank.example", evil),
            ("请看www.bank.example 吧", evil),
            ("bank.example/https://evil.example", evil),
            ("bank.example:https://evil.example", evil),
            ("10.0.0.1", evil),
            ("bank.example", "https://bank.example.evil.example"),
            ("bank.example", "https://bank.example@evil.example"),
            ("bank.example", "https://login.bank.example"),
            ("https://bank.example", "#heading"),
            ("https://bank.example", "mailto:kim@bank.example"),
            ("kim@bank.example", "mailto:kim@evil.example"),
            ("mailto:kim@bank.example", "mailto:kim@evil.example"),
            ("kim@bank.example", evil),
            // Letters that look alike, in the words, in the address and in both.
            ("https://b\u{430}nk.example", "https://bank.example"),
            ("https://bank.example", "https://b\u{430}nk.example"),
            ("https://b\u{430}nk.example", "https://b\u{430}nk.example"),
            (
                "\u{430}\u{440}\u{440}\u{4cf}\u{435}.com",
                "https://xn--80ak6aa92e.com",
            ),
            // Reads as another site than it is.
            (
                "https://bank.example@evil.example",
                "https://bank.example@evil.example",
            ),
            (
                "https://bank.example\u{2215}x.evil.example",
                "https://bank.example\u{2215}x.evil.example",
            ),
        ] {
            assert!(!is_honest(words, address), "{words} to {address}");
        }
    }

    #[test]
    fn honest_links() {
        let page = "https://example.com/a";
        for (words, address) in [
            ("Read more", page),
            ("", page),
            ("https://example.com/a", page),
            ("example.com", page),
            ("www.example.com", page),
            ("http://EXAMPLE.com/…", page),
            ("example.com", "https://www.example.com/a?b=c#d"),
            ("See https://example.com/a, or ask", page),
            ("The outage of bank.example", page),
            ("report.pdf", page),
            ("budget.xls", page),
            ("URL:https://example.com", page),
            ("请看https://example.com", page),
            ("Site:example.com", page),
            ("example.com:443", page),
            ("Mail:kim@example.com", "mailto:kim@example.com"),
            (
                "web.archive.org/web/https://example.com",
                "https://web.archive.org/web/https://example.com",
            ),
            ("node.js", page),
            ("version 1.2.3", page),
            ("1.2", page),
            ("e.g.", page),
            ("and/or", page),
            ("@kim", page),
            ("AB-12: fix", page),
            ("kim@example.com", "mailto:Kim@example.com?subject=Hi"),
            ("https://bücher.example", "https://xn--bcher-kva.example"),
            ("https://пример.example", "https://пример.example/a"),
            ("10.0.0.1", "http://10.0.0.1/"),
        ] {
            assert!(is_honest(words, address), "{words} to {address}");
        }
    }
}
