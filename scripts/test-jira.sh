#!/usr/bin/env bash
# Calls the Jira test site, and only that one. The token can open other sites too.
# Usage: scripts/test-jira.sh GET '/rest/api/3/myself'
#        scripts/test-jira.sh POST '/rest/api/3/issue' '{"fields":{}}'
set -euo pipefail
method=$1 path=$2 body=${3-}
[[ $path == /rest/* ]] || { echo "The path has to start with /rest/" >&2; exit 2; }
dir=${JIRST_TEST_DIR:-$HOME/.config/jirst}
args=(--silent --show-error --fail-with-body --globoff --max-time 60 --request "$method" --header 'Accept: application/json')
[[ -z $body ]] || args+=(--header 'Content-Type: application/json' --data-raw "$body")
# The login goes in through stdin, so it never shows up in the process list.
printf 'user = "%s:%s"\n' "$(tr -d '\r\n' <"$dir/test-email")" "$(tr -d '\r\n' <"$dir/test-token")" |
  curl --config - "${args[@]}" "https://example.atlassian.net$path"
