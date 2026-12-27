#!/usr/bin/env python3
"""Reads and changes the queues of the swarm: every docs/*blocks.md in the repo of the current folder.

queue.py                       what is open, what can start, and how much room there is
queue.py show B07              one block, whole, with what needs it
queue.py set B07 STATUS [--thread ID] [--base B05,B06] [--note TEXT] [--resumed]
queue.py rows F001,F002        sets these rows of the feature map to done
queue.py starts B07            whether a block can start because this one is in review (exit code)
queue.py waits                 the longest chains of blocks that wait for each other

STATUS: todo, busy, review, done, blocked or owner. --base replaces the base, --note is added,
--resumed counts how often its thread was told to go on.
It only changes files. Commit and push yourself.
"""
import argparse, functools, pathlib, re, subprocess, sys

ROOM = 7  # 5 again after C59 (docs/swarm.md, Fast mode); together, over all queues: they share this computer, and with 8 checks were slow and reviews piled up
STATUS = ("todo", "busy", "review", "done", "blocked", "owner")
ID, NEEDS, STATE, NOTES = 0, 4, 5, 6  # columns

root = pathlib.Path(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())


def cells(line):
    return [c.strip() for c in re.split(r"(?<!\\)\|", line.strip().strip("|"))]


def load():
    blocks = {}
    for path in sorted(root.glob("docs/*blocks.md")):
        for number, line in enumerate(path.read_text().split("\n")):
            if re.match(r"\| [A-Z]+\d+ \|", line):
                row = cells(line)
                if len(row) != 7 or row[STATE] not in STATUS:
                    sys.exit(f"{path}:{number + 1}: expected 7 columns with a status in the sixth, found {len(row)}")
                if row[ID] in blocks:
                    sys.exit(f"{path}:{number + 1}: {row[ID]} is there twice")
                blocks[row[ID]] = dict(path=path, line=number, row=row)
    for block in blocks.values():
        block["needs"] = needs(block["row"], blocks)
    return blocks


def needs(row, blocks):
    found = []
    for a, x, b, y in re.findall(r"([A-Z]+)(\d+)(?:\s*-\s*([A-Z]+)(\d+))?", row[NEEDS]):
        ids = [f"{a}{n:0{len(x)}}" for n in range(int(x), int(y) + 1)] if b else [a + x]
        if not b and ids[0] not in blocks:
            sys.exit(f"{row[ID]} needs {ids[0]}, which isn't in a queue")
        found += [i for i in ids if i in blocks]
    return found


def short(block):
    return re.sub(r"\]\([^)]*\)|\[", "", block["row"][2])[:90]


def dependents(blocks):
    direct = {i: {j for j, b in blocks.items() if i in b["needs"]} for i in blocks}

    @functools.cache
    def every(i):
        return direct[i].union(*(every(j) for j in direct[i])) if direct[i] else set()

    return every


def can_start(blocks):
    state = lambda i: blocks[i]["row"][STATE]
    return [i for i in blocks if state(i) == "todo" and all(state(n) in ("done", "review") for n in blocks[i]["needs"])]


def status(blocks):
    state = lambda i: blocks[i]["row"][STATE]
    waiting = dependents({i: b for i, b in blocks.items() if state(i) != "done"})
    opened = [i for i in blocks if state(i) in ("busy", "review")]
    for path in sorted({b["path"] for b in blocks.values()}):
        rows = [b["row"][STATE] for b in blocks.values() if b["path"] == path]
        print(f"{path.name}: " + ", ".join(f"{rows.count(s)} {s}" for s in STATUS if s in rows))
    for s in ("busy", "review", "blocked", "owner"):
        for i in blocks:
            if state(i) == s:
                print(f"  {s}: {i} {short(blocks[i])}\n    {blocks[i]['row'][NOTES][:400]}")
                base = re.search(r"\bbase ([A-Z]+\d+(?:, [A-Z]+\d+)*)( \([^)]*merged\))?", blocks[i]["row"][NOTES])
                if base and not base[2] and s in ("busy", "review") and all(state(b) == "done" for b in base[1].split(", ") if b in blocks):
                    print("    Its whole base is on main now. Its thread may land it.")
    ready = can_start(blocks)
    bases = {i: [n for n in blocks[i]["needs"] if state(n) == "review"] for i in ready}
    ready.sort(key=lambda i: (-len(waiting(i)), len(bases[i])))
    print(f"Open: {', '.join(opened) or 'none'}. Room for {max(0, ROOM - len(opened))} more (at most {ROOM}, and scripts/swarm/usage.sh may say less)")
    for path in sorted({b["path"] for b in blocks.values()}):
        mine = [i for i in ready if blocks[i]["path"] == path]
        print(f"{path.name}: {len(mine) or 'nothing'} can start")
        for i in mine[:ROOM]:
            base = f", base {', '.join(bases[i])}" if bases[i] else ""
            print(f"  can start: {i} {short(blocks[i])}, {len(waiting(i))} wait for it{base}")


def change(block, **new):
    row = block["row"]
    if new.get("status"):
        row[STATE] = new["status"]
    if new.get("thread"):
        rest = re.sub(r"^`(mcp|thread):[^`]*`(, )?", "", row[NOTES]).lstrip(",. ")
        row[NOTES] = f"`{new['thread']}`" + (f"{', ' if rest.startswith('base ') else '. '}{rest}" if rest else "")
    if new.get("base") is not None:
        row[NOTES] = re.sub(r"(^|, |\. )base [A-Z]+\d+(, [A-Z]+\d+)*( \((both |all )?merged\))?", "", row[NOTES])
        if new["base"]:
            thread, rest = re.match(r"(`[^`]*`)?(.*)", row[NOTES], re.S).groups()
            row[NOTES] = f"{thread or ''}, base {', '.join(re.split(r'[, ]+', new['base']))}{rest}"
    if new.get("resumed"):
        times = re.search(r"Resumed (\d+)x", row[NOTES])
        text = f"Resumed {int(times[1]) + 1 if times else 1}x"
        row[NOTES] = row[NOTES].replace(times[0], text) if times else f"{row[NOTES].rstrip('. ')}. {text}".lstrip(". ")
    if new.get("note"):
        note = new["note"].replace("\n", " ").replace("|", "\\|").strip()
        if note not in row[NOTES]:
            row[NOTES] = f"{row[NOTES].rstrip('. ')}. {note}".lstrip(". ")
    lines = block["path"].read_text().split("\n")
    lines[block["line"]] = "| " + " | ".join(row) + " |"
    block["path"].write_text("\n".join(lines))


def rows(ids, check):
    path = root / "docs/feature-map.md"
    text = path.read_text()
    for i in re.split(r"[, ]+", ids):
        text, n = re.subn(rf"^(\| {i} \|(?:[^|\n]*\|){{3}}) [a-z]+ \|", r"\1 done |", text, flags=re.M)
        if n != 1:
            sys.exit(f"{i} isn't in the feature map")
    if not check:
        path.write_text(text)


def waits(blocks):
    @functools.cache
    def chain(i):
        longest = max((chain(n) for n in blocks[i]["needs"] if blocks[n]["row"][STATE] != "done"), key=len, default=())
        return longest + (i,)

    chains = sorted((chain(i) for i, b in blocks.items() if b["row"][STATE] != "done"), key=len, reverse=True)
    for c in chains[:5]:
        print(len(c), " > ".join(c))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = p.add_subparsers(dest="do")
    sub.add_parser("status")
    sub.add_parser("waits")
    sub.add_parser("show").add_argument("id")
    sub.add_parser("starts").add_argument("id")
    r = sub.add_parser("rows")
    r.add_argument("ids")
    r.add_argument("--check", action="store_true", help="only look if they exist")
    s = sub.add_parser("set")
    s.add_argument("id")
    s.add_argument("status", choices=STATUS)
    for name in ("--thread", "--base", "--note"):
        s.add_argument(name)
    s.add_argument("--resumed", action="store_true")
    args = p.parse_args()
    if args.do == "rows":
        return rows(args.ids, args.check)
    blocks = load()
    if args.do in ("show", "set", "starts") and args.id not in blocks:
        sys.exit(f"{args.id} isn't in a queue")
    if args.do == "show":
        print(blocks[args.id]["path"].relative_to(root), *blocks[args.id]["row"], sep="\n")
        print("Needed by:", ", ".join(i for i, b in blocks.items() if args.id in b["needs"]) or "nothing")
    elif args.do == "set":
        state = [b["row"][STATE] for b in blocks.values()]
        if args.status == "busy" and blocks[args.id]["row"][STATE] not in ("busy", "review") and state.count("busy") + state.count("review") >= ROOM:
            sys.exit(f"No room for {args.id}: {ROOM} blocks are open")
        change(blocks[args.id], status=args.status, thread=args.thread, base=args.base, note=args.note, resumed=args.resumed)
    elif args.do == "starts":
        sys.exit(not any(args.id in blocks[i]["needs"] for i in can_start(blocks)))
    elif args.do == "waits":
        waits(blocks)
    else:
        status(blocks)


main()
