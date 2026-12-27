#!/usr/bin/env bash
# TEMPORARY, issue 276, on a branch of its own that is never merged. Runs
# one test of the integration test binary many times in a row with loops of
# other tests of the same binary beside it. A run that passes its time
# limit is counted apart from one that fails.
#
#   stress-276.sh <runs> <copies> <seconds per run> <test> <beside...>
set -uo pipefail
runs="$1"; copies="$2"; limit="$3"; test="$4"; shift 4
temp="${RUNNER_TEMP:-/tmp}"; log="$temp/stress-276.log"; stop="$temp/stress-276.stop"
: > "$log"; rm -f "$stop" "$temp/stress-276.beside"
binary="$(cargo test --workspace --test main --no-run 2>&1 | tee -a "$log" | grep -oE 'target[/\\]debug[/\\]deps[/\\]main-[0-9a-f]+(\.exe)?' | tail -n 1 | tr '\\' '/')"
[ -n "$binary" ] || { cat "$log"; exit 1; }
binary="$PWD/$binary"
sysroot="$(rustc --print sysroot)"; libs="$(rustc --print target-libdir)"
if command -v cygpath > /dev/null; then sysroot="$(cygpath -u "$sysroot")"; libs="$(cygpath -u "$libs")"; fi
export PATH="$PWD/target/debug/deps:$PWD/target/debug:$sysroot/bin:$libs:$PATH"
export LD_LIBRARY_PATH="$PWD/target/debug/deps:$PWD/target/debug:$libs"
cd crates/tests || exit 1

for n in $(seq 1 "$copies"); do
  (
    rounds=0
    while [ ! -e "$stop" ]; do
      timeout -k 5 300 "$binary" "$@" > /dev/null 2>&1; rounds=$((rounds + 1))
    done
    echo "beside, loop $n: $rounds rounds" >> "$temp/stress-276.beside"
  ) &
done


passed=0; failed=0; hung=0; slowest=0
for i in $(seq 1 "$runs"); do
  start=$SECONDS
  timeout -k 5 "$limit" "$binary" --exact "$test" --nocapture > "$temp/stress-276.run" 2>&1; code=$?
  took=$((SECONDS - start)); [ "$took" -gt "$slowest" ] && slowest=$took
  if [ "$code" -eq 124 ] || [ "$code" -eq 137 ]; then hung=$((hung + 1)); result=hung
  elif [ "$code" -eq 0 ] && grep -q '1 passed' "$temp/stress-276.run"; then passed=$((passed + 1)); result=ok
  else failed=$((failed + 1)); result=FAILED; fi
  { echo "=== run $i: $result, $took s"; cat "$temp/stress-276.run"; } >> "$log"
  [ "$result" = ok ] || { echo "run $i $result"; tail -n 60 "$temp/stress-276.run"; }
  [ $((i % 20)) -eq 0 ] && echo "$i runs: $passed passed, $failed failed, $hung hung"
done
touch "$stop"; wait
{
  echo "### $test"; echo
  echo "$runs runs in a row, $copies loops of \`$*\` beside: **$passed passed, $failed failed, $hung hung**, slowest $slowest s."; echo
  echo '```'; cat "$temp/stress-276.beside"; echo '```'
} | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
[ "$passed" -eq "$runs" ]
