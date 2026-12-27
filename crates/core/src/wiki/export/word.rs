//! Pages as a `.doc`, the way Confluence's own export does it: the HTML with its pictures as the
//! parts of a mail, which Word opens as a document. Other programs than Word may not.

use std::{
    collections::HashSet,
    io::{self, Write},
};

use base64::{Engine, engine::general_purpose::STANDARD};

use super::{
    Pack, Report, Saver, Set, address,
    html::{For, one_file},
};

const BETWEEN: &str = "----=_Jirst_Part";
/// Where Word thinks that the parts are. Nothing is there.
const BASE: &str = "file:///C:/export/";

/// All pages in one document.
pub fn word(pack: &Pack, out: &mut dyn Write) -> io::Result<Report> {
    let set = Set::new(pack, "doc");
    let mut saver = Saver::new(None);
    let text = one_file(&set, For::Word, &mut saver)?;
    write!(
        out,
        "MIME-Version: 1.0\r\nContent-Type: multipart/related; type=\"text/html\"; \
         boundary=\"{BETWEEN}\"\r\n\r\n"
    )?;
    part(
        out,
        "text/html; charset=\"utf-8\"",
        "pages.html",
        text.as_bytes(),
    )?;
    let mut done = HashSet::new();
    for (key, ..) in &saver.uses {
        if !done.insert(key) {
            continue;
        }
        let Some(Some(saved)) = saver.all.get(key) else {
            continue;
        };
        if saved.picture.is_none() {
            continue;
        }
        let kind = match saved.path.rsplit_once('.').map(|it| it.1) {
            Some("jpg" | "jpeg") => "jpeg",
            Some("svg") => "svg+xml",
            Some("ico") => "x-icon",
            other => other.unwrap_or("png"),
        };
        // Only this one is in memory.
        match (pack.bytes)(key) {
            Some(bytes) => part(out, &format!("image/{kind}"), &address(&saved.path), &bytes)?,
            // It was there a moment ago, and the text is already written.
            None => {
                let uses = saver.uses.iter().filter(|it| it.0 == *key);
                uses.for_each(|(_, page, name)| set.left_out(*page, name));
            }
        }
    }
    write!(out, "--{BETWEEN}--\r\n")?;
    Ok(set.report.into_inner())
}

fn part(out: &mut dyn Write, kind: &str, path: &str, bytes: &[u8]) -> io::Result<()> {
    write!(
        out,
        "--{BETWEEN}\r\nContent-Type: {kind}\r\nContent-Transfer-Encoding: base64\r\n\
         Content-Location: {BASE}{path}\r\n\r\n"
    )?;
    // 76 letters in a line, as a mail has.
    for line in bytes.chunks(57) {
        write!(out, "{}\r\n", STANDARD.encode(line))?;
    }
    write!(out, "\r\n")
}
