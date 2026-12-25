#!/usr/bin/env bash
# Calls the Jira test site, and only that one. The token can open other sites too.
# Usage: scripts/test-jira.sh GET '/rest/api/3/myself'
#        scripts/test-jira.sh POST '/rest/api/3/issue' '{"fields":{}}'
#        scripts/test-jira.sh POST '/rest/api/3/issue/AB-1/attachments' @photo.png
#        scripts/test-jira.sh POST /gateway/api/graphql '{"query":"{me{user{name}}}"}'
# With JIRST_TEST_HEADERS=1 the answer starts with its status and headers.
set -euo pipefail
method=$1 path=$2 body=${3-}
[[ $path == /rest/* || $path == /wiki/* || $path == /gateway/api/graphql ]] || { echo "The path has to start with /rest/ or /wiki/, or be /gateway/api/graphql" >&2; exit 2; }
dir=${JIRST_TEST_DIR:-$HOME/.config/jirst}
args=(--silent --show-error --fail-with-body --globoff --max-time 60 --request "$method" --header 'Accept: application/json')
if [[ $body == @* ]]; then
  # The quotes let a file name have a comma or semicolon in it.
  args+=(--header 'X-Atlassian-Token: no-check' --form "file=@\"${body#@}\"")
elif [[ -n $body ]]; then
  args+=(--header 'Content-Type: application/json' --data-raw "$body")
fi
[[ -z ${JIRST_TEST_HEADERS-} ]] || args+=(--include)
# The login goes in through stdin, so it never shows up in the process list.
printf 'user = "%s:%s"\n' "$(tr -d '\r\n' <"$dir/test-email")" "$(tr -d '\r\n' <"$dir/test-token")" |
  curl --config - "${args[@]}" "https://example.atlassian.net$path"
