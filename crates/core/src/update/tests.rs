use std::{sync::Arc, thread};

use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use tempfile::TempDir;
use tiny_http::{Response, Server};

use super::*;

const NOW: Version = Version::new(0, 2, 0);

struct Fake {
    updates: Updates,
    dir: TempDir,
    server: Arc<Server>,
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.server.unblock();
    }
}

fn pair() -> Ed25519KeyPair {
    Ed25519KeyPair::from_seed_unchecked(&[7; 32]).unwrap()
}

fn signed(release: &Value) -> String {
    let text = release.to_string();
    let signature = BASE64_STANDARD.encode(pair().sign(text.as_bytes()));
    json!({"signed": text, "signature": signature}).to_string()
}

fn release(version: &str, file: &[u8]) -> Value {
    let sha: String = Sha256::digest(file)
        .iter()
        .map(|it| format!("{it:02x}"))
        .collect();
    let files = json!({FILE: {"size": file.len(), "sha256": sha}});
    json!({"version": version, "date": "2026-12-28", "notes": "### New\n- Boats", "files": files})
}

/// A place with releases that has this feed, and this file for version 0.3.0.
fn fake(feed: String, file: &[u8]) -> Fake {
    let server = Arc::new(Server::http("127.0.0.1:0").unwrap());
    let base = format!("http://{}", server.server_addr());
    let (serving, file) = (server.clone(), file.to_vec());
    thread::spawn(move || {
        for request in serving.incoming_requests() {
            let answer = match request.url() {
                "/latest/download/latest.json" => Response::from_data(feed.clone()),
                it if it == format!("/download/v0.3.0/{FILE}") => Response::from_data(file.clone()),
                _ => Response::from_data("").with_status_code(404),
            };
            let _ = request.respond(answer);
        }
    });
    let dir = tempfile::tempdir().unwrap();
    let key = pair().public_key().as_ref().to_vec();
    let updates = Updates::new(base, key, NOW, dir.path());
    Fake {
        updates,
        dir,
        server,
    }
}

fn found(fake: &Fake) -> Update {
    fake.updates.check().unwrap().unwrap()
}

/// What is left of the update on the disk.
fn left(fake: &Fake) -> usize {
    fs::read_dir(fake.dir.path().join("updates")).map_or(0, Iterator::count)
}

#[test]
fn versions_in_order() {
    let version = |it: &str| it.parse::<Version>();
    assert!(version("0.10.0") > version("0.9.12"));
    assert!(version("1.0.0") > version("0.99.99"));
    for wrong in ["", "1", "1.2", "1.2.3.4", "v1.2.3", "1.2.x", "1.-2.3"] {
        assert_eq!(version(wrong), Err(()), "{wrong}");
    }
    assert_ne!(Version::this(), Version([0; 3]));
}

#[test]
fn downloads_and_waits_for_the_next_start() {
    let fake = fake(signed(&release("0.3.0", b"new")), b"new");
    let update = found(&fake);
    assert_eq!(update.version, Version::new(0, 3, 0));
    assert_eq!(update.notes, "### New\n- Boats");
    assert_eq!(fake.updates.pending(), None);
    fake.updates.download(&update).unwrap();
    assert_eq!(fake.updates.pending(), Some(update.clone()));
    // Not a second time.
    fake.server.unblock();
    fake.updates.download(&update).unwrap();
}

#[test]
fn only_newer_ones() {
    for version in ["0.2.0", "0.1.9"] {
        let fake = fake(signed(&release(version, b"old")), b"old");
        assert_eq!(fake.updates.check().unwrap(), None, "{version}");
    }
}

#[test]
fn nothing_for_this_system() {
    let mut release = release("0.3.0", b"new");
    release["files"] = json!({"Jirst-amiga.lha": {"size": 1, "sha256": ""}});
    assert_eq!(fake(signed(&release), b"").updates.check().unwrap(), None);
}

#[test]
fn a_signature_that_does_not_fit() {
    let right = signed(&release("0.3.0", b"new"));
    // Someone changed one word of it.
    let changed = fake(right.replace("Boats", "Goats"), b"new");
    let error = changed.updates.check().unwrap_err();
    assert!(matches!(error, UpdateError::NotOurs), "{error:?}");
    // Someone else signed it.
    let mut other = fake(right, b"new");
    other.updates.key = BASE64_STANDARD.decode(KEY).unwrap();
    let error = other.updates.check().unwrap_err();
    assert!(matches!(error, UpdateError::NotOurs), "{error:?}");
}

#[test]
fn an_answer_of_something_else() {
    for text in ["", "<html>", "{}", r#"{"signed": 1}"#] {
        let error = fake(text.into(), b"").updates.check().unwrap_err();
        assert!(matches!(error, UpdateError::Answer), "{text}: {error:?}");
    }
}

/// Changed, cut off, and with something behind it.
#[test]
fn a_file_that_is_not_ours() {
    for file in [&b"bad"[..], b"ne", b"", b"new and more"] {
        let fake = fake(signed(&release("0.3.0", b"new")), file);
        let error = fake.updates.download(&found(&fake)).unwrap_err();
        assert!(matches!(error, UpdateError::NotOurs), "{error:?}");
        assert_eq!((fake.updates.pending(), left(&fake)), (None, 0));
    }
}

#[test]
fn no_connection() {
    let mut fake = fake(signed(&release("0.3.0", b"new")), b"new");
    let update = found(&fake);
    fake.updates.releases = "http://127.0.0.1:1".into();
    let error = fake.updates.check().unwrap_err();
    assert!(matches!(error, UpdateError::NoConnection), "{error:?}");
    let error = fake.updates.download(&update).unwrap_err();
    assert!(matches!(error, UpdateError::NoConnection), "{error:?}");
    assert_eq!(left(&fake), 0);
}

#[test]
fn a_file_that_is_gone_from_the_release() {
    let fake = fake(signed(&release("0.4.0", b"new")), b"new");
    let error = fake.updates.download(&found(&fake)).unwrap_err();
    assert!(matches!(error, UpdateError::Answer), "{error:?}");
}

#[test]
fn the_new_one_cleans_up() {
    let mut fake = fake(signed(&release("0.3.0", b"new")), b"new");
    fake.updates.download(&found(&fake)).unwrap();
    fake.updates.now = Version::new(0, 3, 0);
    let place = Place(fake.dir.path().join("Jirst"));
    assert!(!fake.updates.install(&place).unwrap());
    assert_eq!(left(&fake), 0);
}

#[test]
fn a_file_that_changed_on_the_disk() {
    let fake = fake(signed(&release("0.3.0", b"new")), b"new");
    fake.updates.download(&found(&fake)).unwrap();
    fs::write(fake.dir.path().join("updates").join(FILE), "bad").unwrap();
    let place = fake.dir.path().join("Jirst");
    fs::write(&place, "old").unwrap();
    let error = fake.updates.install(&Place(place.clone())).unwrap_err();
    assert!(matches!(error, UpdateError::NotOurs), "{error:?}");
    assert_eq!(fs::read(&place).unwrap(), b"old");
    assert_eq!(left(&fake), 0);
}

#[cfg(unix)]
#[test]
fn the_old_one_stays_until_the_new_one_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let [fresh, place] = ["fresh", "place"].map(|it| dir.path().join(it));
    let program = |app: &Path| fs::read_to_string(app.join("program")).unwrap();
    fs::create_dir(&place).unwrap();
    fs::write(place.join("program"), "old").unwrap();
    assert!(swap(&fresh, &place).is_err());
    assert_eq!(program(&place), "old");
    fs::create_dir(&fresh).unwrap();
    fs::write(fresh.join("program"), "new").unwrap();
    swap(&fresh, &place).unwrap();
    assert_eq!(
        (program(&place), program(&fresh)),
        ("new".into(), "old".into())
    );
}

#[cfg(target_os = "linux")]
mod on_linux {
    use super::*;

    /// A program that writes down that it ran.
    fn program(fake: &Path) -> Vec<u8> {
        format!("#!/bin/sh\necho ran > '{}/ran'\n", fake.display()).into_bytes()
    }

    #[test]
    fn goes_in_and_starts() {
        let mark = tempfile::tempdir().unwrap();
        let file = program(mark.path());
        let fake = fake(signed(&release("0.3.0", &file)), &file);
        fake.updates.download(&found(&fake)).unwrap();
        let place = fake.dir.path().join("Jirst.AppImage");
        fs::write(&place, "old").unwrap();
        assert!(fake.updates.install(&Place(place.clone())).unwrap());
        assert_eq!(fs::read(&place).unwrap(), file);
        let ran = (0..500).any(|_| {
            thread::sleep(Duration::from_millis(10));
            mark.path().join("ran").exists()
        });
        assert!(ran);
    }

    /// It is still the old one, so it doesn't try the same at each start.
    #[test]
    fn once_and_then_when_asked() {
        let fake = fake(signed(&release("0.3.0", b"new")), b"new");
        let update = found(&fake);
        fake.updates.download(&update).unwrap();
        let place = Place(fake.dir.path().join("gone").join("Jirst.AppImage"));
        assert!(fake.updates.install(&place).is_err());
        assert!(fake.updates.was_tried(&update));
        assert!(!fake.updates.install(&place).unwrap());
        assert_eq!(fake.updates.pending(), Some(update));
        fake.updates.try_again();
        assert!(fake.updates.install(&place).is_err());
    }
}
