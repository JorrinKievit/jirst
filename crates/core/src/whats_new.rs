//! What changed in each version of Jirst, from `WHATS_NEW.md`.
//!
//! The same few things in a release that isn't installed yet, so what doesn't fit is left out.

use crate::update::Version;

const ALL: &str = include_str!("../../../WHATS_NEW.md");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edition {
    /// `None` for what is in the next one.
    pub version: Option<Version>,
    /// As `2026-12-28`.
    pub date: Option<chrono::NaiveDate>,
    pub notes: Notes,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Notes {
    pub intro: String,
    pub parts: Vec<Part>,
}

/// "New", "Better" or "Fixed".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub lines: Vec<Line>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    /// Only what matters most has one.
    pub title: Option<String>,
    pub text: String,
}

/// Those built into this Jirst, newest first.
pub fn all() -> Vec<Edition> {
    editions(ALL)
}

fn editions(text: &str) -> Vec<Edition> {
    let parts = text.split("\n## ").skip(1);
    let editions = parts.map(|part| {
        let (head, notes) = part.split_once('\n').unwrap_or((part, ""));
        let (version, date) = head.trim_end().split_once(' ').unwrap_or((head, ""));
        Edition {
            version: version.parse().ok(),
            date: date.trim_matches(['(', ')']).parse().ok(),
            notes: Notes::read(notes),
        }
    });
    editions.filter(|it| it.notes != Notes::default()).collect()
}

impl Notes {
    pub fn read(text: &str) -> Notes {
        let mut notes = Notes::default();
        for line in text.lines().map(str::trim) {
            if let Some(name) = line.strip_prefix("### ") {
                notes.parts.push(Part {
                    name: name.into(),
                    lines: Vec::new(),
                });
            } else if let Some(line) = line.strip_prefix("- ") {
                if let Some(part) = notes.parts.last_mut() {
                    part.lines.push(Line::read(line));
                }
            } else if !line.is_empty() && notes.parts.is_empty() {
                if !notes.intro.is_empty() {
                    notes.intro.push(' ');
                }
                notes.intro += line;
            }
        }
        notes.parts.retain(|it| !it.lines.is_empty());
        notes
    }

    /// Whether it has something that is worth opening a window for.
    pub fn has_highlights(&self) -> bool {
        let mut lines = self.parts.iter().flat_map(|it| &it.lines);
        lines.any(|it| it.title.is_some())
    }
}

impl Line {
    fn read(line: &str) -> Line {
        let titled = line.strip_prefix("**").and_then(|it| it.split_once("**"));
        match titled {
            Some((title, text)) => Line {
                title: Some(title.trim_end_matches('.').into()),
                text: text.trim().into(),
            },
            None => Line {
                title: None,
                text: line.into(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_versions() {
        let text = "# What's new\n\nFor writers.\n\n## Next\n\n## 0.10.0 (2026-12-28)\n\nTwo\nlines.\n\n### New\n\
                    - **Boats.** They float\n- Oars\n\n### Fixed\n\n## 0.9.0 (2026-12-01)\n### Better\n- Sails\n";
        // As Git writes it on Windows.
        assert_eq!(editions(&text.replace('\n', "\r\n")), editions(text));
        let all = editions(text);
        assert_eq!(all.len(), 2, "without the empty one: {all:?}");
        assert_eq!(all[0].version, Some(Version::new(0, 10, 0)));
        assert_eq!(all[0].date, chrono::NaiveDate::from_ymd_opt(2026, 12, 28));
        assert_eq!(all[0].notes.intro, "Two lines.");
        let [part] = &all[0].notes.parts[..] else {
            panic!("{all:?}")
        };
        assert_eq!(part.name, "New");
        assert_eq!(part.lines[0].title.as_deref(), Some("Boats"));
        assert_eq!(part.lines[0].text, "They float");
        assert_eq!(part.lines[1].title, None);
        assert_eq!(part.lines[1].text, "Oars");
        assert!(all[0].notes.has_highlights());
        assert!(!all[1].notes.has_highlights());
    }

    /// Every line of the real one is somewhere, and only three words are above them.
    #[test]
    fn the_real_one() {
        let all = all();
        assert!(!all.is_empty());
        let count = ALL.lines().filter(|it| it.starts_with("- ")).count();
        let parts: Vec<_> = all.iter().flat_map(|it| &it.notes.parts).collect();
        assert_eq!(parts.iter().map(|it| it.lines.len()).sum::<usize>(), count);
        for part in parts {
            assert!(
                ["New", "Better", "Fixed"].contains(&&*part.name),
                "{part:?}"
            );
            for line in &part.lines {
                assert!(!line.text.contains(['*', '`', '[']), "only words: {line:?}");
            }
        }
        // `scripts/release.sh` gives each one a date.
        let released = all.iter().filter(|it| it.version.is_some());
        assert!(released.into_iter().all(|it| it.date.is_some()));
        assert!(all.iter().skip(1).all(|it| it.version.is_some()));
    }
}
