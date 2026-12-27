//! Sending someone a link to content. Confluence has no request for its own way of sharing.

use gpui_kit::{Context, Entity, Window};
use jirst_core::wiki::links::link_to;
use url::Url;

use super::page::PageView;
use crate::shell::Shell;

/// Opens the mail program with the title and the link. No words of the page go along.
pub fn by_email(shell: &mut Shell, id: u64, _: &mut Window, cx: &mut Context<Shell>) {
    let site = shell.session().credentials.site.clone();
    let target = shell.target(id);
    let link = target.as_ref().and_then(|it| {
        let key = &it.space.as_ref()?.key;
        link_to(&site, key, &it.content, None, None)
    });
    let (Some(target), Some(link)) = (target, link) else {
        return shell.say("Confluence has no link to this".into(), cx);
    };
    cx.open_url(&mail(&target.content.title, &link));
}

fn mail(title: &str, link: &Url) -> String {
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    // A form writes a space as "+", and a mail program would show that.
    let part = |text: &str| {
        let text: String = url::form_urlencoded::byte_serialize(text.as_bytes()).collect();
        text.replace('+', "%20")
    };
    let body = format!("{title}\r\n{link}");
    format!("mailto:?subject={}&body={}", part(&title), part(&body))
}

/// The heading that someone is at.
pub fn copy_heading(shell: &mut Shell, page: &Entity<PageView>, cx: &mut Context<Shell>) {
    match page.read(cx).link_to_heading(cx) {
        Some(url) => shell.copy_text(url.into(), "Copied the link to the heading".into(), cx),
        None => shell.say("There is no heading here".into(), cx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_titles_in_a_mail() {
        let link = Url::parse("https://example.atlassian.net/wiki/spaces/HR/pages/2/A+b?x=1&y=2");
        let mail = mail("50% off & more\r\nBcc: x@y.z + é", &link.unwrap());
        // Nothing of the title can add another field or recipient.
        assert_eq!(mail.matches('&').count(), 1);
        let mail = Url::parse(&mail).unwrap();
        assert_eq!((mail.scheme(), mail.path()), ("mailto", ""));
        let parts: Vec<_> = mail.query_pairs().into_owned().collect();
        assert_eq!(parts[0].1, "50% off & more Bcc: x@y.z + é");
        assert!(parts[1].1.ends_with("/pages/2/A+b?x=1&y=2"));
    }
}
