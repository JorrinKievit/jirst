#!/usr/bin/env bash
# Calls the Jira test site, and only that one. Its address, email and token are in ~/.config/jirst. The token can open other sites too.
# Usage: scripts/test-jira.sh GET '/rest/api/3/myself'
#        scripts/test-jira.sh POST '/rest/api/3/issue' '{"fields":{}}'
#        scripts/test-jira.sh POST '/rest/api/3/issue/AB-1/attachments' @photo.png
#        scripts/test-jira.sh POST /gateway/api/graphql '{"query":"{me{user{name}}}"}'
#        scripts/test-jira.sh GET '/rest/api/3/field' '' '.[].name'          a filter for jq as the last argument
#        scripts/test-jira.sh find 'project = BFIB and labels = B230' [key,summary,status]
#        scripts/test-jira.sh make BFIB Task 'A summary' B230       prints its key. The label is that of your block
#        scripts/test-jira.sh dead GET '/rest/api/3/myself'         with a login that doesn't work
# With JIRST_TEST_HEADERS=1 the answer starts with its status and headers.
set -euo pipefail
case $1 in
find)
  "$0" GET "/rest/api/3/search/jql?maxResults=100&fields=${3:-summary,status}&jql=$(jq -rn --arg q "$2" '$q | @uri')" '' \
    '(.issues[] | [.key, (.fields // {} | to_entries[] | .value | if type == "object" then (.name // .displayName // .value // .key // tojson) else tostring end)] | join(" | ")), (if .isLast == false then "There are more than 100" else empty end)'
  exit ;;
make)
  [[ ${5-} =~ ^[A-Z]+[0-9]+$ ]] || { echo "End with the label of your block, such as B230" >&2; exit 2; }
  types=$("$0" GET "/rest/api/3/issue/createmeta/$2/issuetypes" '' '.issueTypes[] | [.id, .untranslatedName, .name] | @tsv')
  type=$(awk -F'\t' -v t="$3" '$2 == t || $3 == t {print $1; exit}' <<<"$types")
  [[ $type ]] || { printf '%s has no type %s. It has:\n%s\n' "$2" "$3" "$types" >&2; exit 2; }
  "$0" POST /rest/api/3/issue "$(jq -n --arg p "$2" --arg t "$type" --arg s "$4" --arg l "$5" \
    '{fields: {project: {key: $p}, issuetype: {id: $t}, summary: $s, labels: [$l]}}')" .key
  exit ;;
dead)
  temp=$(mktemp -d)
  trap 'rm -rf "$temp"' EXIT
  echo nobody@example.com >"$temp/test-email"
  echo wrong >"$temp/test-token"
  cp "${JIRST_TEST_DIR:-$HOME/.config/jirst}/test-site" "$temp/"
  JIRST_TEST_HEADERS=1 JIRST_TEST_DIR=$temp "$0" "${@:2}"
  exit ;;
esac
method=$1 path=$2 body=${3-} filter=${4-}
[[ $path == /rest/* || $path == /wiki/* || $path == /gateway/api/graphql ]] || { echo "The path has to start with /rest/ or /wiki/, or be /gateway/api/graphql" >&2; exit 2; }
dir=${JIRST_TEST_DIR:-$HOME/.config/jirst}
args=(--silent --show-error --fail-with-body --globoff --max-time 60 --request "$method" --header 'Accept: application/json')
if [[ $body == @* ]]; then
  # The quotes let a file name have a comma or semicolon in it.
  args+=(--header 'X-Atlassian-Token: no-check' --form "file=@\"${body#@}\"")
elif [[ -n $body ]]; then
  args+=(--header 'Content-Type: application/json' --data-raw "$body")
fi
[[ -z ${JIRST_TEST_HEADERS-} || $filter ]] || args+=(--include)
answer=$(mktemp)
trap 'rm -f "$answer"' EXIT
# The login goes in through stdin, so it never shows up in the process list.
printf 'user = "%s:%s"\n' "$(tr -d '\r\n' <"$dir/test-email")" "$(tr -d '\r\n' <"$dir/test-token")" |
  curl --config - "${args[@]}" "https://$(tr -d '\r\n' <"$dir/test-site")$path" >"$answer" || code=$?
if [[ $filter && ! ${code-} ]]; then jq -r "$filter" "$answer"
elif [[ $filter ]]; then cat "$answer" >&2
else cat "$answer"; fi
exit "${code-0}"
