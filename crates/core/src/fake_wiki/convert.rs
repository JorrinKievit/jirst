//! Confluence working out the macros in a text.

use serde_json::{Value, json};

use super::{Answer, Ask, FakeWiki, State};

/// A text that was sent, with what it becomes.
pub struct Job {
    /// The whole answer.
    done: Value,
    /// Whether someone asked for it before. The first time it isn't done.
    asked: bool,
    /// Whether someone got the result.
    is_given: bool,
}

/// Looks at a text that came in.
pub type Look = Box<dyn Fn(&Value) + Send>;

impl FakeWiki {
    /// What a macro with this key becomes. Without this it is its key.
    pub fn converts(&self, key: &str, html: &str) {
        self.state().converts.insert(key.into(), html.into());
    }

    /// Nothing gets done before this many came in, however long that takes.
    pub fn converts_after(&self, count: usize) {
        self.state().jobs_first = count;
    }

    /// How many texts it worked on at the same time, at most.
    pub fn most_converts(&self) -> usize {
        self.state().most_jobs
    }

    /// Looks at every text that comes in to be worked out.
    pub fn on_convert(&self, f: impl Fn(&Value) + Send + 'static) {
        self.state().on_convert = Some(Box::new(f));
    }
}

impl State {
    pub(super) fn convert(&mut self, ask: &Ask) -> Option<Answer> {
        let (method, path) = ask.parts();
        Some(match (method, path.as_slice()) {
            ("POST", ["v1", "contentbody", "convert", "async", "export_view"]) => {
                let page = ask.get("contentIdContext")?;
                if ask.who.is_none() {
                    let why = "Anonymous access is not allowed if any content identifiers are \
                               present in the request";
                    return Some(ask.nobody(403, "api.PermissionException", why));
                }
                if !self.contents.contains_key(&page.parse().unwrap()) {
                    return Some(ask.missing(&format!("Cannot find content with id {page}")));
                }
                assert_eq!(ask.body["representation"], "atlas_doc_format");
                let doc: Value = serde_json::from_str(ask.body["value"].as_str()?).unwrap();
                if let Some(look) = &self.on_convert {
                    look(&doc);
                }
                let macros = doc["content"].as_array().unwrap().iter();
                let html = macros.map(|it| {
                    let key = it["attrs"]["extensionKey"].as_str().unwrap();
                    let html = self.converts.get(key).map(String::as_str);
                    html.unwrap_or(match key {
                        "cheese" => "I like cheese!",
                        key => key,
                    })
                });
                let html: String = html.collect();
                let id = format!("{}__{page}", self.jobs.len());
                let job = Job {
                    done: json!({"status": "COMPLETED", "representation": "export_view",
                        "value": html}),
                    asked: false,
                    is_given: false,
                };
                self.jobs.insert(id.clone(), job);
                let now = self.jobs.values().filter(|it| !it.is_given).count();
                self.most_jobs = self.most_jobs.max(now);
                (200, json!({"asyncId": id}))
            }
            (
                "POST",
                [
                    "v1",
                    "contentbody",
                    "convert",
                    "async",
                    to @ ("storage" | "atlas_doc_format"),
                ],
            ) => {
                // Nobody gets one too, that only nobody can read.
                let from = &ask.body["representation"];
                assert_ne!(from, to);
                let done = self.converted(to, ask.body["value"].as_str()?);
                let id = format!("{}__", self.jobs.len());
                let job = Job {
                    done,
                    asked: false,
                    is_given: false,
                };
                self.jobs.insert(id.clone(), job);
                (200, json!({"asyncId": id}))
            }
            ("GET", ["v1", "contentbody", "convert", "async", id]) => {
                if ask.who.is_none() {
                    let why = "User must be authenticated to get non anonymous conversion job.";
                    return Some(ask.nobody(401, "AuthenticationRequiredException", why));
                }
                let is_held = self.jobs.len() < self.jobs_first;
                let Some(job) = self.jobs.get_mut(*id) else {
                    let why = r"ID must match pattern: ^[\w-:]*_-{0,1}\w*_{0,1}\w*$";
                    let (status, mut answer) = ask.bad(why);
                    // Only here it says that this is fine.
                    answer["data"]["valid"] = true.into();
                    return Some((status, answer));
                };
                // Also after the last one came in, everyone looks once more. One too many has that
                // time to show up.
                if is_held || !std::mem::replace(&mut job.asked, true) {
                    return Some((200, json!({"status": "WORKING"})));
                }
                job.is_given = true;
                (200, job.done.clone())
            }
            _ => return None,
        })
    }
}

impl Ask {
    fn nobody(&self, status: u16, kind: &str, why: &str) -> Answer {
        let why = format!("com.atlassian.confluence.api.service.exceptions.{kind}: {why}");
        let (status, mut answer) = self.refusal(status, &why);
        answer["data"] =
            json!({"authorized": false, "valid": true, "errors": [], "successful": false});
        (status, answer)
    }
}
