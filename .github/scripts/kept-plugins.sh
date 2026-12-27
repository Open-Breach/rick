#!/usr/bin/env bash
# Lays out the plugins of earlier Ricks that every new one has to load and
# use (specs/plugin-boundary.md §8), those .github/kept-plugins.txt names,
# one folder for each line, and prints where. The tests of
# crates/tests/tests/kept.rs use them:
#
#   RICK_KEPT_PLUGINS="$(.github/scripts/kept-plugins.sh)" \
#     cargo test -p tests --test main -- kept::
#
# A release gives its plugins as they were published, each in its folder: the
# archive's and the packages of this platform. A commit is built, and gives
# the libraries alone.
set -euo pipefail

root="$(git rev-parse --show-toplevel)"
# Not in the target folder that CI keeps between runs.
work="${RUNNER_TEMP:-$root/target}/kept-plugins"
work="${work//\\//}"
sets="$work/sets"
rm -rf "$sets"
mkdir -p "$sets"

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64) platform=linux-x64 ;;
  Linux-aarch64) platform=linux-arm64 ;;
  Darwin-arm64) platform=macos-arm64 ;;
  MINGW*-x86_64 | MSYS*-x86_64) platform=windows-x64 ;;
  *) echo "kept-plugins.sh: no Rick for $(uname -sm)" >&2; exit 1 ;;
esac
python="$(command -v python3 || command -v python)"

# from_release <tag> <folder>
from_release() {
  local tag="$1" into="$2" files="$work/$1" archive
  local url="https://github.com/Open-Breach/rick/releases/download/$tag"
  case "$platform" in
    linux-*) archive="rick-${tag#v}-$platform.tar.gz" ;;
    *) archive="rick-${tag#v}-$platform.zip" ;;
  esac
  mkdir -p "$files"
  curl -fsSL --retry 5 -o "$files/SHA256SUMS.txt" "$url/SHA256SUMS.txt"
  "$python" - "$url" "$files" "$into" "$archive" "$platform" << 'PY'
import hashlib, io, pathlib, subprocess, sys, tarfile, zipfile

url, files, into, archive, platform = sys.argv[1:]
files, into = pathlib.Path(files), pathlib.Path(into)
sums = dict(line.split()[::-1] for line in (files / "SHA256SUMS.txt").read_text().splitlines())
sums = {name.lstrip("*"): sha256 for name, sha256 in sums.items()}
packages = [name for name in sums if name.endswith(f"-{platform}.rkp")]
for name in [archive, *packages]:
    file = files / name
    if not file.exists() or hashlib.sha256(file.read_bytes()).hexdigest() != sums[name]:
        subprocess.run(["curl", "-fsSL", "--retry", "5", "-o", file, f"{url}/{name}"], check=True)
    data = file.read_bytes()
    if hashlib.sha256(data).hexdigest() != sums[name]:
        sys.exit(f"{name} is not the file SHA256SUMS.txt names")
    if name.endswith(".tar.gz"):
        with tarfile.open(fileobj=io.BytesIO(data)) as tar:
            held = [(m.name, tar.extractfile(m).read()) for m in tar if m.isfile()]
    else:
        with zipfile.ZipFile(io.BytesIO(data)) as packed:
            held = [(n, packed.read(n)) for n in packed.namelist() if not n.endswith("/")]
    for path, content in held:
        # Of the archive what is under plugins/, which holds a folder for
        # each plugin, as a package does.
        path = "/" + path.replace("\\", "/")
        if name == archive:
            _, found, path = path.partition("/plugins/")
            if not found:
                continue
        to = into / path.lstrip("/")
        if ".." in to.parts:
            sys.exit(f"{name} holds {path}")
        to.parent.mkdir(parents=True, exist_ok=True)
        to.write_bytes(content)
PY
}

# from_commit <commit> <toolchain> <folder> <crate>...
from_commit() {
  local commit="$1" toolchain="$2" into="$3" tree crate
  shift 3
  tree="$work/$commit"
  # A checkout of CI has one commit.
  git -C "$root" cat-file -e "$commit^{commit}" 2> /dev/null \
    || git -C "$root" fetch --quiet --depth 1 origin "$commit"
  if [ ! -e "$tree" ]; then
    git -C "$root" worktree prune
    git -C "$root" worktree add --quiet --detach "$tree" "$commit"
  fi
  git -C "$tree" checkout --quiet --detach "$commit"
  rustup toolchain install "$toolchain" --profile minimal --no-self-update
  for crate in "$@"; do
    # As `cargo xtask boundary` builds them there: with the feature of that
    # name, and without the flag that has them share the standard library.
    # One at a time, since one that links another needs it without the
    # feature. The toolchain is over that of rust-toolchain.toml, and a cargo
    # that runs this one hands its own programs down.
    (
      cd "$tree"
      unset CARGO RUSTC CARGO_ENCODED_RUSTFLAGS CARGO_TARGET_DIR
      RUSTUP_TOOLCHAIN="$toolchain" RUSTFLAGS="-C rpath=no" __CARGO_DEFAULT_LIB_METADATA=boundary \
        cargo build --locked --lib --target-dir target/boundary --features boundary -p "$crate"
    )
    cp "$tree/target/boundary/debug/"*"${crate//-/_}".{so,dylib,dll} "$into/" 2> /dev/null || true
    [ -n "$(find "$into" -name "*${crate//-/_}.*")" ] || { echo "kept-plugins.sh: no library of $crate" >&2; exit 1; }
  done
}

{
  while read -r protocol kind which rest; do
    case "$protocol" in "" | "#"*) continue ;; esac
    into="$sets/$protocol-$which"
    mkdir -p "$into"
    case "$kind" in
      release) from_release "$which" "$into" ;;
      # shellcheck disable=SC2086 # the toolchain, then the crates
      commit) set -- $rest; toolchain="$1"; shift; from_commit "$which" "$toolchain" "$into" "$@" ;;
      *) echo "kept-plugins.sh: neither a release nor a commit: $kind" >&2; exit 1 ;;
    esac
  done < <(tr -d '\r' < "$root/.github/kept-plugins.txt")
} >&2
echo "$sets"
