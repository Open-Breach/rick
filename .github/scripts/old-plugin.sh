#!/usr/bin/env bash
# Builds the hex preview behind the C interface from an older commit of
# Rick, with an older compiler than this one's, and prints the path of its
# library (issue 392). The test
# `boundary::a_plugin_of_an_older_commit_and_another_compiler` loads it:
#
#   RICK_OLD_PLUGIN="$(.github/scripts/old-plugin.sh)" \
#     cargo test -p tests --test main -- boundary::a_plugin_of_an_older
#
# The commit is the first that speaks protocol 1 as it was settled and
# builds on every platform. It stays: a plugin built from it has to load for
# as long as specs/plugin-boundary.md §8 promises.
set -euo pipefail

COMMIT="421e17e3e3f3c721a74c74d4c87073c879023286"
TOOLCHAIN="1.98.0"

root="$(git rev-parse --show-toplevel)"
# Not in the target folder that CI keeps between runs.
tree="${RUNNER_TEMP:-$root/target}/old-plugin"

{
  # A checkout of CI has one commit.
  git -C "$root" cat-file -e "$COMMIT^{commit}" 2> /dev/null \
    || git -C "$root" fetch --quiet --depth 1 origin "$COMMIT"
  if [ ! -e "$tree" ]; then
    git -C "$root" worktree prune
    git -C "$root" worktree add --quiet --detach "$tree" "$COMMIT"
  fi
  git -C "$tree" checkout --quiet --detach "$COMMIT"
  rustup toolchain install "$TOOLCHAIN" --profile minimal --no-self-update
} >&2

cd "$tree"
# Over the version of rust-toolchain.toml. A cargo that runs this one hands
# its own programs down.
unset CARGO RUSTC RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_TARGET_DIR
export RUSTUP_TOOLCHAIN="$TOOLCHAIN"
cargo xtask boundary | grep ext_preview_hex
