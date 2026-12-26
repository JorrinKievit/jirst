#!/usr/bin/env bash
# Shows how much of the Claude limits is used, when they reset, and how many blocks may be busy.
# Reads the numbers Claude sends with its answers from T3 Code's logs, so it asks nobody anything.
# Usage: scripts/swarm/usage.sh [provider instance, default both accounts]
# ponytail: depends on T3 Code's log format, which can change. Without numbers it says 3.
set -euo pipefail
if [[ $# == 0 ]]; then
  for account in claudeAgent claudeAgent_work2; do echo "== $account"; "$0" "$account"; done
  exit
fi
python3 - "$1" "${T3_LOGS:-$HOME/.t3/userdata/logs/provider}" <<'PY'
import datetime, glob, json, os, sys, time

instance, folder = sys.argv[1:]
now = time.time()
newest = ("", None)
for path in glob.glob(f"{folder}/*.log"):
    try:
        if os.path.getmtime(path) < now - 7 * 86400:
            continue
        lines = open(path, errors="replace")
    except FileNotFoundError:  # T3 Code removes old ones while we look
        continue
    for line in lines:
        if '"rate_limit_event"' not in line or f"provider-instance:{instance}:" not in line:
            continue
        try:
            event = json.loads(line[line.index("{"):])["event"]["payload"]
            windows = event["rate_limit_info"]["unifiedWindows"]
        except (ValueError, KeyError, TypeError):
            continue
        if event.get("type") == "rate_limit_event":
            newest = max(newest, (line[1:25], windows), key=lambda n: n[0])

at, windows = newest
if not windows:
    sys.exit(print("No numbers found. Blocks that may be busy: 3"))
print(f"Measured {at}")
full = ahead = False
for name, hours in (("five_hour", 5), ("seven_day", 168)):
    if name not in windows:
        continue
    used, reset = windows[name]["utilization"], windows[name]["resetsAt"]
    if reset <= now:
        print(f"{name}: has reset since")
        continue
    gone = 1 - (reset - now) / (hours * 3600)
    full |= used >= 0.9
    ahead |= used >= gone
    when = datetime.datetime.fromtimestamp(reset).strftime("%a %d %b %H:%M")
    print(f"{name}: {used:.0%} used, {gone:.0%} of the time gone, resets {when}")
print("Blocks that may be busy:", 1 if full else 3 if ahead else 6)
PY
