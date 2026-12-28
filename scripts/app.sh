#!/usr/bin/env bash
# Runs the Windows app with the driver, without taking focus, and keeps it open between commands.
# <name> is the block, such as b230, or b230/made for a second one. Its data, pictures and copied
# program are in %USERPROFILE%\\jirst-build\\<name>, so it keeps no build folder busy.
#   app.sh build <name>             builds this worktree and copies the program. Again after a change, once stopped
#   app.sh made <name>              fills its data with the made-up site of 10,000 work items
#   app.sh made-wiki <name>         adds the made-up Confluence of 20,000 pages to it
#   app.sh start <name> [gallery]   opens it. SIZE=900x700 for another window
#   app.sh login <name>             signs in at the test site
#   app.sh do <name> <<<'commands'  one per line, see the skill jirst-windows-app. Besides those of the driver:
#                                   shot x (a picture, prints its path), both x (light and dark), ls button tab (what is in view)
#   app.sh stop <name>              closes it
#   app.sh clean <name>             deletes its folder
set -euo pipefail; bad=0
cmd=${1:?See the top of this file} name=${2:?Which name?}; shift 2
[[ $name =~ ^[bc][0-9]+(/[a-z0-9-]+)?$ ]] || { echo "Start the name with your block: b230" >&2; exit 2; }
cd "$(dirname "$0")/.."
here=$PWD
home=${WINHOME:-$(cd /mnt/c && wslpath "$(cmd.exe /c 'echo %USERPROFILE%' 2>/dev/null </dev/null | tr -d '\r')")}
dir=$home/jirst-build/$name run=$HOME/.cache/jirst/app/$name
answers() { grep -c '^{"ok":' "$run/out" || true; }
alive() { [[ -s $run/pid ]] && kill -0 "$(<"$run/pid")" 2>/dev/null; }
send() { # prints the answer; lines of JIRST_TIMING come in between, so only count answers
  local n end=$((SECONDS + ${T:-60})); n=$(answers)
  alive || { echo "the app isn't running: tail $run/err" >&2; exit 1; }
  printf '%s\n' "$1" 1<>"$run/in" # <> never blocks, also when nobody reads
  until (($(answers) > n)); do
    alive || (($(answers) > n)) || { echo "the app closed: tail $run/err" >&2; exit 1; }
    ((SECONDS < end)) || { echo "no answer to: ${1%% *}" >&2; exit 1; }
    sleep .05
  done
  grep '^{"ok":' "$run/out" | sed -n "$((n + 1))p"
}
check() { # an empty answer: send has said why, and the rest can't work either
  [[ $1 ]] || exit 1
  [[ $1 == '{"ok":true'* ]] || { echo "${2%% *}: ${1:0:400}"; bad=1; }
}
shot() {
  local r; r=$(send "screenshot \"$(wslpath -m "$dir")/$1.png\""); check "$r" "shot $1"
  ffmpeg -y -loglevel error -i "$dir/$1.png" -vf scale=1400:-1 "$run/$1.png" </dev/null && echo "$run/$1.png"
}
list() {
  jq -r '.elements[]? | select(.visible) | [.role, .path[-1], .label, .value,
    "@\(.bounds | "\(.x + .width / 2 | floor) \(.y + .height / 2 | floor)")",
    (if .focused then "focused" else empty end), (if .disabled then "disabled" else empty end)] | map(. // "") | join(" | ")'
}
case $cmd in
build)
  alive && { echo "stop it first" >&2; exit 1; }
  COPY="$dir/jirst.exe" scripts/win.sh build -q -p jirst --features driver </dev/null ;;
made|made-wiki)
  alive && { echo "stop it first" >&2; exit 1; }
  mkdir -p "$dir/data"
  example=make_site; [[ $cmd == made ]] || example=make_wiki_site
  JIRST_DIR=$(wslpath -w "$dir/data") WSLENV=JIRST_DIR scripts/win.sh run -q -p jirst-core --example $example </dev/null ;;
clean)
  while read -r pid; do kill -0 "$(<"$pid")" 2>/dev/null && { echo "stop ${pid#"$HOME/.cache/jirst/app/"} first" >&2; exit 1; }; done < <(find "$run" -name pid 2>/dev/null)
  rm -rf "$dir" "$run" ;;
start)
  alive && { echo "already running" >&2; exit 1; }
  mkdir -p "$dir/data" "$run"; rm -f "$run/in"; mkfifo "$run/in"; : >"$run/out"
  export JIRST_DIR GPUI_KIT_DRIVER=stdin GPUI_KIT_DRIVER_SIZE=${SIZE:-1400x900} JIRST_TIMING=1
  JIRST_DIR=$(wslpath -w "$dir/data")
  export WSLENV=JIRST_DIR:GPUI_KIT_DRIVER:GPUI_KIT_DRIVER_SIZE:JIRST_TIMING:JIRST_OWN_CHANGES:JIRST_RELEASES:HTTPS_PROXY
  [[ -x $dir/jirst.exe ]] || { echo "Run app.sh build $name first" >&2; exit 1; }
  cd /mnt/c
  setsid "$dir/jirst.exe" "$@" <>"$run/in" >"$run/out" 2>"$run/err" &
  echo $! >"$run/pid"
  T=${T:-60} send windows ;;
do)
  while IFS= read -r line || [[ $line ]]; do
    set -f; words=($line); set +f
    case ${words[0]-} in
    '' | '#'*) ;;
    shot) shot "${words[1]}" ;;
    both) for m in light dark; do send "appearance $m" >/dev/null; send 'wait 300' >/dev/null; shot "${words[1]}-$m"; done ;;
    ls) for r in "${words[@]:1}"; do send "find role:$r" | list; done ;;
    find) r=$(send "$line"); check "$r" "$line"; list <<<"$r" ;;
    *) r=$(send "$line"); check "$r" "$line" ;;
    esac
  done
  exit $bad ;;
login) # the token stays out of command lines, output and pictures
  t() { tr -d '\r\n' <~/.config/jirst/"$1"; }
  field() { # nothing is typed unless this field has the focus
    "$here/scripts/app.sh" do "$name" <<<"click id:$1" && "$here/scripts/app.sh" do "$name" <<<"find id:$1" | grep -q '| focused' ||
      { echo "$1 can't be filled in: is this the sign-in screen?" >&2; exit 1; }
    { echo 'key ctrl-a'; echo "type $2"; } | "$here/scripts/app.sh" do "$name" >/dev/null || { echo "typing in $1 failed" >&2; exit 1; }
  }
  field site "$(t test-site)"
  field email "$(t test-email)"
  field token "$(t test-token)"
  "$here/scripts/app.sh" do "$name" <<<$'click id:sign-in\nwait 8000' ;;
stop)
  send quit >/dev/null; for _ in {1..100}; do alive || { rm -f "$run/pid"; exit 0; }; sleep .1; done
  echo "still running, pid $(<"$run/pid")" >&2; exit 1 ;;
esac
