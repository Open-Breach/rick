#!/usr/bin/env bash
# Allows the plugins in a per-user plugins folder, as the user does who
# answers Rick's question about each (specs/system-integration.md §9): a
# plugin unpacked there by hand came from nobody Rick knows, and is loaded
# only when `rick.toml` holds the hash of its folder.
#
#   allow-plugins.sh <config>
#
#   <config>   Rick's configuration directory, with plugins/ in it. Its
#              rick.toml is written, and must not be there before.
#
# The hash is that of the list `<sha256>  <path in the folder>` of its files
# in the order of their paths, the one the question shows
# (crates/app/src/trust.rs).
set -euo pipefail
config="$1"
export LC_ALL=C

if command -v sha256sum > /dev/null; then sum="sha256sum"; else sum="shasum -a 256"; fi
settings="$config/rick.toml"
if [ -e "$settings" ]; then
  echo "allow-plugins.sh: $settings is there already" >&2
  exit 1
fi

# The hash alone, of standard input: what follows it differs by platform.
sha256() { $sum | cut -c 1-64; }

folder_sha256() {
  (cd "$1" && find . -type f | sed 's|^\./||' | sort | while IFS= read -r file; do
    printf '%s  %s\n' "$(sha256 < "$file")" "$file"
  done) | sha256
}

{
  echo "[plugins.allowed]"
  for folder in "$config"/plugins/*/; do
    printf '%s = "%s"\n' "$(basename "$folder")" "$(folder_sha256 "$folder")"
  done
} > "$settings"
cat "$settings"
