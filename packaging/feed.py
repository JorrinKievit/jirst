#!/usr/bin/env python3
"""Writes dist/latest.json, which every installed Jirst reads, and dist/notes.md for GitHub.

Usage: RELEASE_KEY="$(cat key.pem)" packaging/feed.py 0.2.0

The key signs the text in "signed" as it is, so nobody has to agree on how JSON is written.
"""
import base64, datetime, hashlib, json, os, pathlib, re, subprocess, sys, tempfile

ROOT = pathlib.Path(__file__).parent.parent
FILES = ["Jirst-mac-arm64.zip", "Jirst-windows-x64-setup.exe", "Jirst-linux-x64.AppImage"]


def notes(version):
    text = (ROOT / "WHATS_NEW.md").read_text(encoding="utf-8")
    found = re.search(rf"^## {re.escape(version)} \((\S+)\)\n(.*?)(?=^## |\Z)", text, re.M | re.S)
    if not found or "- " not in found[2]:
        sys.exit(f"WHATS_NEW.md says nothing about {version}")
    return datetime.date.fromisoformat(found[1]), found[2].strip()


def feed(version, date, text, names):
    """The content of latest.json about these files in dist."""
    files = {}
    for name in names:
        content = (ROOT / "dist" / name).read_bytes()
        files[name] = {"size": len(content), "sha256": hashlib.sha256(content).hexdigest()}
    signed = json.dumps({"version": version, "date": str(date), "notes": text, "files": files}, ensure_ascii=False)
    with tempfile.TemporaryDirectory() as folder:
        key, message = pathlib.Path(folder, "key"), pathlib.Path(folder, "message")
        key.touch(mode=0o600)
        key.write_text(os.environ["RELEASE_KEY"].strip() + "\n")
        message.write_bytes(signed.encode())
        command = ["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", key, "-in", message]
        signature = subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout
        # A signature with another key would leave every installed Jirst behind.
        command = ["openssl", "pkey", "-in", key, "-pubout", "-outform", "DER"]
        public = subprocess.run(command, check=True, stdout=subprocess.PIPE).stdout[-32:]
    source = (ROOT / "crates/core/src/update.rs").read_text(encoding="utf-8")
    if base64.b64encode(public).decode() != re.search(r'const KEY: &str = "(.*?)"', source)[1]:
        sys.exit("RELEASE_KEY isn't the other half of KEY in crates/core/src/update.rs")
    return json.dumps({"signed": signed, "signature": base64.b64encode(signature).decode()})


def main(version):
    date, text = notes(version)
    if sys.argv[2:] == ["--check"]:
        return
    dist = ROOT / "dist"
    (dist / "latest.json").write_text(feed(version, date, text, FILES), encoding="utf-8")
    (dist / "notes.md").write_text(f"""{text}

### Download
| | |
|---|---|
| Mac with an Apple chip | [Jirst-mac-arm64.dmg](https://github.com/JorrinKievit/jirst/releases/download/v{version}/Jirst-mac-arm64.dmg) |
| Windows | [Jirst-windows-x64-setup.exe](https://github.com/JorrinKievit/jirst/releases/download/v{version}/Jirst-windows-x64-setup.exe) |
| Linux | [Jirst-linux-x64.AppImage](https://github.com/JorrinKievit/jirst/releases/download/v{version}/Jirst-linux-x64.AppImage) |

Your Mac or Windows [warns the first time](https://github.com/JorrinKievit/jirst#install). Jirst updates itself after that.
""", encoding="utf-8")


if __name__ == "__main__":
    main(sys.argv[1])
