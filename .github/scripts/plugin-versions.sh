#!/usr/bin/env bash
# Checks that a plugin which changed since the last release has a new version
# (specs/plugin-boundary.md §8). A release publishes a plugin when the
# registry does not have its version yet, so a change under the old version
# would reach nobody who has the plugin.
#
#   plugin-versions.sh [<tag>]
#
# <tag> is the release to compare with; without it the newest tag vX.Y.Z
# this commit has behind it. A plugin changed when a file of its crate did,
# the README and the tests aside. What changed in a crate it links does not
# count: whether a plugin needs that is for whoever changes it to say, and
# the crates it could be are printed. The GStreamer runtime of the media
# plugin's packages is not in its crate and counts, by its version in
# release.yml.
set -euo pipefail
cd "$(git rev-parse --show-toplevel)"

last="${1:-$(git describe --tags --abbrev=0 --match 'v*.*.*' --exclude '*-*' HEAD^)}"
echo "compared with $last"

version_of() { sed -n 's/^version = "\(.*\)"$/\1/p' | head -1; }
runtime_at() { git show "$1:.github/workflows/release.yml" | sed -n 's/^  GSTREAMER_VERSION: "\(.*\)"$/\1/p'; }
# The version of the workspace, which a plugin had before it had its own.
then_all="$(git show "$last:Cargo.toml" | version_of)"
links="$(cargo metadata --no-deps --format-version 1 --locked)"

failed=""
for manifest in crates/ext-*/Cargo.toml; do
  dir="$(dirname "$manifest")"
  crate="$(basename "$dir")"
  now="$(version_of < "$manifest")"
  # Compiled into the binary: it has the version of Rick.
  [ -n "$now" ] || continue
  before="$(git show "$last:$manifest" 2> /dev/null | version_of || true)"
  if ! git cat-file -e "$last:$manifest" 2> /dev/null; then
    echo "$crate $now: new"
    continue
  fi
  before="${before:-$then_all}"
  if [ "$now" != "$before" ]; then
    if [ "$(printf '%s\n' "$before" "$now" | sort -V | tail -1)" != "$now" ]; then
      echo "::error::$crate went from $before back to $now"
      failed=yes
    else
      echo "$crate $before -> $now"
    fi
  elif ! git diff --quiet "$last" HEAD -- "$dir" ":!$dir/README.md" ":!$dir/tests" ":!$dir/src/tests.rs" ":!$dir/src/tests"; then
    echo "::error::$crate changed since $last and is still $now: give it a new version in $manifest"
    failed=yes
  elif [ "$crate" = ext-preview-media ] && [ "$(runtime_at "$last")" != "$(runtime_at HEAD)" ]; then
    echo "::error::the GStreamer runtime of $crate changed since $last and it is still $now: give it a new version in $manifest"
    failed=yes
  else
    shared=""
    for link in $(jq -r --arg name "$crate" '.packages[] | select(.name == $name).dependencies[] | select(.path and .kind == null).name' <<< "$links"); do
      git diff --quiet "$last" HEAD -- "crates/$link/src" || shared="$shared $link"
    done
    echo "$crate $now: unchanged${shared:+; it links what changed:$shared}"
  fi
done
[ -z "$failed" ]
