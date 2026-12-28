#!/usr/bin/env python3
"""Plays a recording of the fake Confluence on the test site, and writes down what that answers.

Usage: scripts/record-wiki.py crates/core/src/fake_wiki/recorded/pages.json

You write the steps, this fills in `status` and `answer`:
  "send"    method and address. `{page}` is what an earlier step kept
  "body"    `{"adf": [blocks]}` in it is a text, and `"file": [name, content]` sends a file,
            whose content can be "base64:..."
  "keep"    by name, where something is in the answer: {"page": "/id"}
  "only"    the parts of the answer that matter: ["/results/0/id"]. Everything without it
  "pause"   seconds before it
  "login"   "dead" for one that doesn't work
  "wait"    ask again for at most this many seconds, until there are results or the task is done
What differs each time becomes "*", and the storage format that comes along unasked is left out.
Everything made here has a title, or a name for a space, that starts with the block that wrote the
steps, such as "C09 ". What starts with that is removed afterwards.
"""
import base64, json, os, pathlib, re, subprocess, sys, tempfile, time

ROOT = pathlib.Path(__file__).parent.parent
SITE = "https://" + pathlib.Path("~/.config/jirst/test-site").expanduser().read_text().strip()
BORING = {"_expandable", "ncsStepVersion", "editui", "edituiv2", "tinyui", "self", "ari", "context",
          "base64EncodedAri", "macroRenderedOutput", "friendlyWhen", "by", "elapsedTime", "history", "extensions",
          "friendlyLastModified", "_parentId",
          "contentTypeModified", "ncsStepVersionSource", "confRev", "webuiLink", "mediaTypeDescription"}
VARIES = {"createdAt", "createdDate", "when", "position", "childPosition", "inlineMarkerRef", "inline-marker-ref",
          "fileId", "resolutionLastModifiedAt", "macroId", "cursor", "updatedAt", "completedAt",
          "legacyAnchorId", "cqlQuery", "searchDuration", "lastUpdated", "lastModified", "favouritedDate"}


def call(step, names):
    fill = lambda text: re.sub(r"\{(\w+)\}", lambda m: names.get(m[1], m[0]), text)
    method, path = fill(step["send"]).split(" ", 1)
    body = step.get("body")
    with tempfile.TemporaryDirectory() as folder:
        if isinstance(body, dict) and "file" in body:
            name, content = body["file"]
            data = base64.b64decode(content[7:]) if content.startswith("base64:") else content.encode()
            (pathlib.Path(folder) / name).write_bytes(data)
            body = f"@{folder}/{name}"
        elif body is not None:
            body = json.dumps(texts(json.loads(fill(json.dumps(body)))))
        login = ["dead"] if step.get("login") == "dead" else []
        command = [ROOT / "scripts/test-jira.sh", *login, method, path, *([body] if body is not None else [])]
        out = subprocess.run(command, capture_output=True, text=True, env={**os.environ, "JIRST_TEST_HEADERS": "1"})
    head, answer = "", out.stdout.replace("\r\n", "\n")
    while answer.startswith("HTTP/"):
        head, _, answer = answer.partition("\n\n")
    if not head:
        sys.exit(f"{step['send']}: no answer. {out.stderr}")
    try:
        answer = json.loads(answer) if answer.strip() else None
    except ValueError:
        answer = "*"
    return int(head.split()[1]), answer


def texts(value):
    if isinstance(value, dict):
        if set(value) == {"adf"}:
            doc = {"type": "doc", "version": 1, "content": value["adf"]}
            return {"representation": "atlas_doc_format", "value": json.dumps(doc)}
        return {k: texts(v) for k, v in value.items()}
    return [texts(v) for v in value] if isinstance(value, list) else value


def at(value, path):
    for part in path.split("/")[1:]:
        value = value[int(part) if isinstance(value, list) else part]
    return value


def clean(value, names, key="", inside=""):
    if key in VARIES and value not in (None, ""):
        return "*"
    if isinstance(value, dict):
        if key == "atlas_doc_format":
            value = {**value, "value": json.loads(value["value"])}
        return {k: clean(v, names, k, key) for k, v in value.items()
                if k not in BORING and (key, k) != ("body", "storage")}
    if isinstance(value, list):
        return [clean(v, names) for v in value]
    text = str(value)
    if key == "title" and inside == "macroMetadata":
        return "*"
    if key == "value" and isinstance(value, str) and value.startswith("{"):
        return "*"
    if isinstance(value, bool) or value is None:
        return value
    for name, it in names.items():
        if it and text == it:
            return "{%s}" % name
    if isinstance(value, str):
        for name, it in sorted(names.items(), key=lambda pair: -len(pair[1])):
            if len(it) > 4:
                value = value.replace(it, "{%s}" % name)
        value = re.sub(r"(cursor|draftShareId|pageId|focusedCommentId)=[^&{]+", r"\1=*", value)
        value = re.sub(r"/att\d+/", "/*/", re.sub(r"%2F\d+%2F", "%2F*%2F", value))
        if re.fullmatch(r"\d{4,}|att\d+|[0-9a-f]{8}-[0-9a-f-]{27}|[0-9a-f]{12}", value):
            return "*"
    elif isinstance(value, int) and value > 9999:
        return "*"
    return value


def main(file):
    steps = json.loads(pathlib.Path(file).read_text())
    _, me = call({"send": "GET /rest/api/3/myself"}, {})
    names = {"site": SITE, "me": me["accountId"], "name": me["displayName"], "mail": me.get("emailAddress", "")}
    _, space = call({"send": "GET /wiki/api/v2/spaces?keys=C01"}, {})
    names.update(space=space["results"][0]["id"], home=space["results"][0]["homepageId"])
    made = []
    label = re.search(r'"(?:title|name)": "(C\d+ )', json.dumps(steps))[1]
    try:
        for step in steps:
            time.sleep(step.get("pause", 0))
            until = time.time() + step.get("wait", 0)
            step["status"], answer = call(step, names)
            while time.time() < until and not (answer.get("results") or answer.get("finished") or answer.get("status") == "COMPLETED"):
                time.sleep(1)
                step["status"], answer = call(step, names)
            print(step["status"], step["send"])
            new = re.match(r"POST /wiki/api/v2/(pages|blogposts|folders|whiteboards|databases|embeds)(\?|$)", step["send"])
            if step["status"] < 300 and new:
                made.append((new[1], answer["id"]))
            for name, path in step.get("keep", {}).items() if step["status"] < 300 else ():
                names[name] = str(at(answer, path))
            if "only" in step:
                step["answer"] = {path: clean(at(answer, path), names, path.split("/")[-1]) for path in step["only"]}
            else:
                step["answer"] = clean(answer, names)
    finally:
        _, pages = call({"send": f"GET /wiki/api/v2/spaces/{names['space']}/pages?limit=250"}, {})
        made += [("pages", it["id"]) for it in pages["results"] if it["title"].startswith(label)]
        _, below = call({"send": f"GET /wiki/api/v2/pages/{names['home']}/descendants?depth=5&limit=250"}, {})
        made += [(it["type"] + "s", it["id"]) for it in below["results"] if it["title"].startswith(label)]
        for kind, one in reversed(list(dict.fromkeys(made))):
            for end in ("", "?purge=true", "?draft=true"):
                call({"send": f"DELETE /wiki/api/v2/{kind}/{one}{end}"}, {})
        _, spaces = call({"send": "GET /wiki/api/v2/spaces?limit=250"}, {})
        for it in spaces["results"]:
            if it["name"].startswith(label) and any(it["key"].upper() in step["send"].upper() + json.dumps(step.get("body", "")).upper() for step in steps):
                call({"send": f"DELETE /wiki/rest/api/space/{it['key']}"}, {})
    write(file, steps, names["mail"])


def write(file, steps, mail=None):
    order = ["why", "send", "login", "pause", "wait", "body", "keep", "only", "status", "answer"]
    lines = [",\n  ".join(f'"{k}": {json.dumps(s[k], ensure_ascii=False)}' for k in order if k in s) for s in steps]
    text = "[\n" + ",\n".join(f" {{{line}}}" for line in lines) + "\n]\n"
    assert not mail or mail not in text
    pathlib.Path(file).write_text(text)


if __name__ == "__main__":
    main(sys.argv[1])
