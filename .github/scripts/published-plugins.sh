#!/usr/bin/env bash
# Downloads the plugin packages a release leaves out, since the registry has
# them already: the separate plugins that did not change
# (specs/plugin-boundary.md §8). The smoke test installs them beside the
# release's own, as a user has them who updates Rick.
#
#   published-plugins.sh <index> <manifest> <platform> <dir>
#
#   <index>      the registry's index.json (Open-Breach/trebuchet,
#                docs/spec.md 7.2)
#   <manifest>   plugins-<platform>.json of this release
#   <dir>        where the packages go
#
# Of a plugin the manifest does not list, the build of the highest version
# among those of the releases up to this one that have a protocol: one without
# loads in the release it was made with and no other, and a later release may
# speak what this one does not.
set -euo pipefail
index="$1" manifest="$2" platform="$3" dir="$4"
mkdir -p "$dir"

if command -v sha256sum > /dev/null; then sum="sha256sum"; else sum="shasum -a 256"; fi
count=0
while IFS=$'\t' read -r url sha256; do
  url="${url%$'\r'}" sha256="${sha256%$'\r'}"
  file="$dir/$(basename "$url")"
  curl -fsSL --retry 3 -o "$file" "$url"
  echo "$sha256  $file" | $sum -c -
  count=$((count + 1))
done < <(jq -r --arg platform "$platform" --slurpfile manifest "$manifest" '
  def key: split(".") | map(tonumber? // 0);
  ($manifest[0].plugins | map(.id)) as $here
  | ($manifest[0].app_version | key) as $rick
  | .apps.rick.plugins[]
  | select(.id as $id | $here | index($id) | not)
  | [.builds[] | select(.platform == $platform and .protocol != null and (.app_version | key) <= $rick)]
  | max_by(.version | key)
  | select(. != null) | [.url, .sha256] | @tsv' "$index")
echo "$count packages of the registry in $dir"
