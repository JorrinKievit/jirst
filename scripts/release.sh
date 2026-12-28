#!/usr/bin/env bash
# Releases what is on main: scripts/release.sh 0.2.0
# Pushes a commit with the version and the tag v0.2.0. GitHub does the rest, see .github/workflows/release.yml.
# Only when the owner asks for a release. Everyone with Jirst gets it.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"
version=${1-}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "Give a version such as 0.2.0" >&2; exit 2; }
[[ -z $(git status --porcelain) ]] || { echo "Commit first" >&2; exit 2; }
git fetch --quiet origin main --tags
[[ $(git rev-parse HEAD) == $(git rev-parse origin/main) ]] || { echo "This isn't what is on main" >&2; exit 2; }
now=$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml)
[[ $version != "$now" && $(printf '%s\n' "$now" "$version" | sort -V | tail -1) == "$version" ]] ||
  { echo "$version isn't newer than $now" >&2; exit 2; }
sed -i "s/^version = \"$now\"\$/version = \"$version\"/" Cargo.toml
sed -i "s/^## Next\$/## Next\n\n## $version ($(date +%F))/" WHATS_NEW.md
undo() { git checkout --quiet Cargo.toml Cargo.lock WHATS_NEW.md; }
packaging/feed.py "$version" --check || { undo; exit 1; }
PATH="$HOME/.cargo/bin:$PATH" cargo update --quiet --workspace --offline || { undo; exit 1; }
git commit --quiet --all --message "Release $version"
git tag "v$version"
# Both or neither.
git push --quiet --atomic origin HEAD:main "v$version" || { git tag --delete "v$version"; git reset --quiet --hard HEAD~; exit 1; }
echo "v$version is building: https://github.com/JorrinKievit/jirst/actions"
