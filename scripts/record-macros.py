#!/usr/bin/env python3
"""Has the test site work out macros, and writes down what came out next to the pages it came from.

Usage: scripts/record-macros.py crates/core/src/wiki/macros/recorded.json

You write the `cases`, this fills in the rest:
  "macro"   its key
  "params"  by name. `{me}` is the account
  "on"      the title of the page it is on. "C19 host" when it says nothing
  "titles"  the content that the answer links to, in order. Of a table of contents each heading with its depth
  "text"    all words of the answer
`pages` are those of the space C19, which was made for this, and in C01 the blog posts and what is right below its
home page. The account is `70121:kim`, "Kim Sample", in the file.
"""
import concurrent.futures, html, json, os, pathlib, re, subprocess, sys, time

ROOT = pathlib.Path(__file__).parent.parent


def call(method, path, body=None):
    command = [ROOT / "scripts/test-jira.sh", method, path, *([json.dumps(body)] if body is not None else [])]
    out = subprocess.run(command, capture_output=True, text=True)
    if out.returncode:
        sys.exit(f"{method} {path}: {out.stdout[:300]} {out.stderr[:200]}")
    return json.loads(out.stdout)


def everything(path):
    found, base = [], "/wiki"
    while path:
        answer = call("GET", path)
        found += answer["results"]
        after = answer["_links"].get("next")
        path = after and (after if after.startswith("/wiki") else base + after)
    return found


ACCOUNT = call("GET", "/rest/api/3/myself")
ME, NAME = ACCOUNT["accountId"], ACCOUNT["displayName"]


def hidden(value):
    """Without who it is."""
    text = json.dumps(value, ensure_ascii=False)
    for theirs in (ME, ME.replace(":", "%3A")):
        text = text.replace(theirs, "70121:kim")
    return json.loads(text.replace(NAME, "Kim Sample"))


def page(it, kind, space, doc=True):
    text = it.get("body", {}).get("atlas_doc_format", {}).get("value")
    return {
        "id": int(it["id"]), "kind": "live" if it.get("subtype") == "live" else kind, "space": space,
        "title": it["title"], "parent": it.get("parentId") and int(it["parentId"]), "position": it.get("position"),
        "made": it["createdAt"], "changed": it["version"]["createdAt"], "version": it["version"]["number"],
        "labels": [], "starred": False, "doc": json.loads(text) if doc and text else None,
    }


def pages():
    keys = {space["key"]: space for space in everything("/wiki/api/v2/spaces?limit=250")}
    found = []
    for key in ("C19", "C01"):
        space = keys[key]
        whole = key == "C19"
        for kind, address in (("page", "pages"), ("blog", "blogposts")):
            for it in everything(f"/wiki/api/v2/spaces/{space['id']}/{address}?limit=250&body-format=atlas_doc_format"):
                if whole or kind == "blog" or space["homepageId"] in (it["id"], it["parentId"]):
                    found.append(page(it, kind, key, whole))
        cql = f"space = {key} and type = folder"
        for it in call("GET", f"/wiki/rest/api/content/search?cql={cql.replace(' ', '%20')}")["results"]:
            it = call("GET", f"/wiki/api/v2/folders/{it['id']}")
            made = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime(it["createdAt"] / 1000)) \
                if isinstance(it["createdAt"], int) else it["createdAt"]
            if whole or it["parentId"] == space["homepageId"]:
                found.append(page({**it, "createdAt": made}, "folder", key))
    ids = "%20".join(["id", "in", "(" + ",".join(str(it["id"]) for it in found) + ")"])
    address = f"/wiki/rest/api/content/search?cql={ids}&limit=200&expand=metadata.labels,metadata.currentuser.favourited"
    around = {int(it["id"]): it["metadata"] for it in call("GET", address)["results"]}
    for it in found:
        about = around[it["id"]]
        it["labels"] = [label["name"] for label in about["labels"]["results"] if label["prefix"] == "global"]
        it["starred"] = about["currentuser"].get("favourited", {}).get("isFavourite", False)
    return found


def headings(answer):
    """The entries of a table of contents that is a list, with their depth."""
    found, depth = [], 0
    for tag in re.finditer(r"<(/?)ul|(?:<span class='TOCOutline'>([\d.]+)</span>\s*)?<a href='#[^']*'>(.*?)</a>", answer):
        if tag[3] is None:
            depth += -1 if tag[1] else 1
        else:
            found.append([depth, tag[2], html.unescape(re.sub("<[^>]+>", "", tag[3]))])
    return found


def work_out(case, ids):
    params = {name: {"value": value.replace("{me}", ME)} for name, value in case["params"].items()}
    attrs = {"extensionType": "com.atlassian.confluence.macro.core", "extensionKey": case["macro"],
             "parameters": {"macroParams": params}}
    doc = {"type": "doc", "version": 1, "content": [{"type": "extension", "attrs": attrs}]}
    to = f"/wiki/rest/api/contentbody/convert/async/export_view?contentIdContext={ids[case.get('on', 'C19 host')]}"
    task = call("POST", to, {"representation": "atlas_doc_format", "value": json.dumps(doc)})["asyncId"]
    for _ in range(60):
        answer = call("GET", f"/wiki/rest/api/contentbody/convert/async/{task}")
        if answer["status"] in ("COMPLETED", "FAILED"):
            break
        time.sleep(0.2)
    answer = re.sub(r"<style.*?</style>|<fieldset.*?</fieldset>", "", answer.get("value") or "", flags=re.S)
    if case["macro"].startswith("toc"):
        case["titles"] = headings(answer)
    else:
        links = re.finditer(r"<a [^>]*href=\"([^\"]*)\"[^>]*>(.*?)</a>", answer, flags=re.S)
        content = re.compile(r"/pages/|/blog/|/folder/|/overview")
        links = [html.unescape(re.sub("<[^>]+>", "", link[2])).strip() for link in links if content.search(link[1])]
        case["titles"] = [title for title in links if title]
    text = html.unescape(re.sub(r"<[^>]+>", " ", answer))
    case["text"] = re.sub(r"\s+", " ", text).strip()
    return case


def main():
    path = pathlib.Path(sys.argv[1])
    recorded = json.loads(path.read_text())
    recorded["pages"] = pages()
    ids = {it["title"]: it["id"] for it in recorded["pages"]}
    recorded["now"] = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    # Several of the same macro at once get each other's parameters. Four at once gave a 429.
    kinds = {case["macro"]: [] for case in recorded["cases"]}
    for case in recorded["cases"]:
        kinds[case["macro"]].append(case)
    with concurrent.futures.ThreadPoolExecutor(3) as pool:
        list(pool.map(lambda cases: [work_out(case, ids) for case in cases], kinds.values()))
    recorded = hidden(recorded)
    rows = lambda name: ",\n".join(json.dumps(it, ensure_ascii=False) for it in recorded[name])
    path.write_text(f'{{"now": "{recorded["now"]}",\n"pages": [\n{rows("pages")}],\n"cases": [\n{rows("cases")}]}}\n')


main()
