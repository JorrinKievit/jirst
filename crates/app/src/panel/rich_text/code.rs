//! A code block of a page: its language, the numbers of its lines, "Wrap" and "Copy".

use gpui_kit::{
    AnyElement, ClipboardItem, SharedString,
    assets::IconName,
    component::{
        ActiveTheme, Icon, Sizable, WindowExt,
        button::{Button, ButtonVariants},
        h_flex,
        tooltip::Tooltip,
    },
    div,
    prelude::*,
    px,
};
use jirst_core::adf::Block;

use super::{
    Draw, TextKind, cut, scale, text_style,
    words::{NUMBER_GAP, Words},
};
use crate::{message::Notification, theme::ActiveRoles};

impl Draw<'_> {
    pub(super) fn code_on_page(&mut self, block: &Block) -> AnyElement {
        let Block::Code {
            language,
            text,
            wrap,
            numbered,
            ..
        } = block
        else {
            return div().into_any_element();
        };
        let index = self.next_of("code-block");
        let first = *wrap;
        // As in Confluence, only until someone leaves the page.
        let wrap = self.state(format!("wrap-{index}"), |_| first);
        let wraps = *wrap.read(self.cx);
        let mut line = self.own_line(Words::plain(text), &[], false);
        let mut before = px(12.);
        if *numbered {
            line = line.numbered();
            let digits = text.lines().count().max(1).to_string().len();
            before += NUMBER_GAP + px(digits as f32 * 8.5 * scale(self.window));
        }
        let line = div().py_2().pl(before).pr_3().child(line);
        let label: SharedString = match name_of(language.as_deref(), text) {
            Some((name, true)) => name,
            Some((name, false)) => format!("{name} (detected)").into(),
            None => "Code".into(),
        };
        let body = match wraps {
            true => div().whitespace_normal().child(line),
            false => self.sideways("code", label.clone(), div().flex().child(line.flex_none())),
        };
        let roles = self.cx.roles();
        let all = SharedString::from(text.clone());
        // Which code, for a screen reader.
        let line = text.trim().lines().next().unwrap_or("nothing");
        let (which, wrap_or_not) = (cut(line, 60), if wraps { "Unwrap" } else { "Wrap" });
        let is_wide = Button::new(("wrap", index))
            .ghost()
            .xsmall()
            .label(wrap_or_not)
            .accessibility_label(format!("{wrap_or_not} code: {which}"))
            .on_click(move |_, _, cx| {
                cx.stop_propagation();
                wrap.update(cx, |wrap, cx| {
                    *wrap = !*wrap;
                    cx.notify();
                });
            });
        let copy = Button::new(("copy", index))
            .ghost()
            .xsmall()
            .icon(Icon::new(IconName::Copy))
            .label("Copy")
            .accessibility_label(format!("Copy code: {which}"))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(all.to_string()));
                window.push_notification(Notification::success("Copied the code"), cx);
            });
        let head = h_flex()
            .gap_1()
            .pl_3()
            .pr_1()
            .pt_1()
            .text_xs()
            .text_color(roles.text_muted)
            .child(
                div()
                    .id(("language", index))
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(label.clone())
                    .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx)),
            )
            .child(is_wide)
            .child(copy);
        let body = match wraps {
            true => text_style(div(), TextKind::Code, self.cx)
                .whitespace_normal()
                .child(body),
            false => text_style(div(), TextKind::Code, self.cx).child(body),
        };
        div()
            .rounded(self.cx.theme().radius)
            .bg(roles.sunken)
            .child(head)
            .child(body)
            .into_any_element()
    }
}

/// The languages that Confluence finds by itself, with what their code has.
const SIGNS: [(&str, &[&str]); 12] = [
    (
        "Rust",
        &["fn ", "let mut ", "impl ", "pub ", "::", "&str", "println!"],
    ),
    ("Go", &["package ", "func ", ":= ", "fmt.", "import ("]),
    (
        "Java",
        &[
            "public class ",
            "private ",
            "public static void",
            "System.out",
            "new ",
        ],
    ),
    (
        "TypeScript",
        &[
            "interface ",
            ": string",
            ": number",
            "const ",
            "export type ",
            "=> ",
        ],
    ),
    (
        "JavaScript",
        &["function ", "const ", "=> ", "console.log", "let ", "==="],
    ),
    (
        "Python",
        &["def ", "import ", "elif ", "print(", "self.", "None"],
    ),
    (
        "Ruby",
        &["def ", "end\n", "puts ", "require ", "do |", ".each"],
    ),
    (
        "SQL",
        &[
            "SELECT ",
            "FROM ",
            "WHERE ",
            "INSERT INTO ",
            "JOIN ",
            "GROUP BY ",
        ],
    ),
    (
        "HTML",
        &["<!DOCTYPE html", "<html", "<div", "</div>", "<head", "</p>"],
    ),
    (
        "CSS",
        &["px;", "color:", "margin:", "display:", "{\n", "@media"],
    ),
    (
        "Shell",
        &["#!/bin/", "echo ", "fi\n", "sudo ", "export ", "| grep"],
    ),
    ("JSON", &[]),
];

/// The language as people write it, and whether someone chose it. Without a choice it is a guess,
/// and only when the code has three signs of one language and fewer of the others.
fn name_of(chosen: Option<&str>, code: &str) -> Option<(SharedString, bool)> {
    if let Some(chosen) = chosen.filter(|it| !matches!(*it, "text" | "none" | "plaintext")) {
        let known = SIGNS.iter().map(|(name, _)| *name);
        let known = known.chain(["PHP", "XML", "YAML", "C#", "C++", "Kotlin", "Swift"]);
        let mut known = known.filter(|name| name.eq_ignore_ascii_case(chosen));
        let name = known.next().map(String::from).unwrap_or_else(|| {
            let mut letters = chosen.chars();
            let first = letters.next().map(|it| it.to_uppercase().to_string());
            first.unwrap_or_default() + letters.as_str()
        });
        return Some((name.into(), true));
    }
    if chosen.is_some() {
        return None;
    }
    /// Enough to see what it is.
    const LOOK_AT: usize = 4000;
    let start = &code[..code.floor_char_boundary(LOOK_AT)];
    if start.trim_start().starts_with(['{', '['])
        && code.len() <= LOOK_AT
        && serde_json::from_str::<serde_json::Value>(code).is_ok()
    {
        return Some(("JSON".into(), false));
    }
    let count = |signs: &[&str]| signs.iter().filter(|sign| start.contains(**sign)).count();
    let mut found: Vec<_> = SIGNS.iter().map(|it| (count(it.1), it.0)).collect();
    found.sort_by_key(|it| std::cmp::Reverse(it.0));
    let is_clear = found[0].0 >= 3 && found[0].0 > found[1].0;
    is_clear.then(|| (found[0].1.into(), false))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages() {
        let name = |chosen, code: &str| {
            let found = name_of(chosen, code);
            found.map(|(name, is_chosen)| (name.to_string(), is_chosen))
        };
        let is = |name: &str, chosen| Some((name.to_string(), chosen));
        assert_eq!(name(Some("javascript"), ""), is("JavaScript", true));
        assert_eq!(name(Some("haskell"), ""), is("Haskell", true));
        assert_eq!(name(Some("text"), "SELECT a FROM b WHERE c"), None);
        assert_eq!(name(None, "SELECT a FROM b WHERE c"), is("SQL", false));
        assert_eq!(name(None, "{\"a\": [1]}"), is("JSON", false));
        let rust = "pub fn a() {\n    let mut b = 1;\n    println!(\"{b}\");\n}";
        assert_eq!(name(None, rust), is("Rust", false));
        // Too little to be sure.
        assert_eq!(name(None, "npm install"), None);
        assert_eq!(name(None, "const a = () => 1"), None);
    }
}
