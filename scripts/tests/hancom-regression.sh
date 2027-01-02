#!/usr/bin/env bash
# Self test for scripts/hancom-regression.sh, run by scripts/check.sh.
#
# The gate's value is in what it refuses, so this exercises the refusals rather
# than a happy path: a delegated generator that dies early, a rerun that fails
# over a destination that already holds a published generation, a command that
# fails around the publication, a destination in use, an interruption between
# staging and publish, an allowlisted case failing for a reason the allowlist
# does not describe, an unmanaged publish target, and the coverage accounting
# that makes the index proof rather than assertion.
#
# The hwp binary and the delegated generator are stubbed (scripts/tests/stub-*),
# so this runs in about a minute and needs no release build. What is under test
# is the gate's own control flow, which does not depend on real HWP bytes. The
# two exceptions are the font-manifest end-to-end check, which runs the debug
# binary's certify on an emitted policy (HWP_REGRESSION_CERTIFY_BIN overrides),
# and the cases that run the real tools/gen_verification_set.sh with the stub
# binary: Series O under failglob, its cleanup, and a directory it cannot make.
set -uo pipefail
# A caller's POSIX mode would keep bash from reading BASH_ENV in the cases that set it.
unset POSIXLY_CORRECT

# With CDPATH set, `cd` would print the directory.
unset CDPATH
REPO="$(cd "$(dirname "$0")/../.." && pwd)"
GATE="$REPO/scripts/hancom-regression.sh"
STUB_HWP="$REPO/scripts/tests/stub-hwp.sh"
STUB_GEN="$REPO/scripts/tests/stub-generator.sh"
INDEX_NAME='hancom-regression-index.json'

# Without it every path below would start at the root of the file system.
ROOT="$(mktemp -d)" && [ -n "$ROOT" ] || { echo 'no temporary directory' >&2; exit 1; }
trap 'rm -rf "$ROOT" ${STUBS:+"$STUBS"}' EXIT
# The stubs go first in PATH, which a colon in the path of the temporary directory would split.
case "$ROOT" in
  *:*) STUBS="$(mktemp -d /tmp/hancom-regression-stubs.XXXXXX)" ;;
  *) STUBS="$ROOT/stubs" && mkdir "$STUBS" ;;
esac && [ -n "$STUBS" ] || { echo 'no directory for the stubs' >&2; exit 1; }

# Bash expands the value of BASH_ENV, so the path goes in a variable of its own.
shell_env=('BASH_ENV=$SHELL_ENV_FILE' "SHELL_ENV_FILE=$ROOT/shell-env")

failures=0
pass() { printf 'ok   %s\n' "$1"; }
fail() { printf 'FAIL %s: %s\n' "$1" "$2" >&2; failures=$((failures + 1)); }

# run <destination> [env assignments...] - run the gate, echo its exit status.
run_gate() {
  local dest="$1"
  shift
  local status=0
  env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" "$@" \
    bash "$GATE" "$dest" >"$dest.log" 2>&1 || status=$?
  printf '%s' "$status"
}

# Whether a staging directory is left. From inside: the path can hold characters of a pattern.
staging_in() { (cd "$1" && compgen -G '.staging-*') >/dev/null 2>&1; }

# Exercise the same path forms users commonly pass from the repository root.
# The gate must resolve both executables before its P3 directory change.
run_gate_relative_paths() {
  local dest="$1"
  shift
  local status=0
  (cd "$REPO" && \
    env HWP_BIN='scripts/tests/stub-hwp.sh' \
      HWP_REGRESSION_GENERATOR='scripts/tests/stub-generator.sh' "$@" \
      bash "$GATE" "$dest") >"$dest.log" 2>&1 || status=$?
  printf '%s' "$status"
}

# The path and hash of every file that `current` in destination $1 serves.
served_files() { (cd -P "$1/current/" && find . -type f -exec shasum -a 256 {} + | sort); }
# Does destination $1 still serve exactly the files listed in $2? A failed listing is no yes.
serves_same_files() {
  local now
  now="$(served_files "$1")" && [[ "$2" == *"$INDEX_NAME"* && "$now" == "$2" ]]
}

# The expected-case manifest as the gate itself declares it, so the coverage
# assertion below checks the real list rather than a copy that can drift.
expected_cases() {
  awk '/^EXPECTED_CASES=\(/ { grab = 1; next } grab && /^\)/ { exit } grab { print }' "$GATE" \
    | tr -s ' \t' '\n' | sed '/^$/d'
}

# --- 0. the bash that macOS ships --------------------------------------------
# It is 3.2, whose parser gives up on an apostrophe in a heredoc inside $(...).
# shellcheck disable=SC2016  # expanded by the shell under test
if [[ "$(/bin/bash -c 'echo "${BASH_VERSINFO[0]}"' 2>/dev/null)" == '3' ]]; then
  if /bin/bash -n "$GATE" 2>"$ROOT/parse.log"; then
    pass 'the script parses under bash 3.2'
  else
    fail 'bash 3.2' "$(head -1 "$ROOT/parse.log")"
  fi
fi

# --- 1. a delegated generator that exits early fails closed ------------------
dest="$ROOT/early"
mkdir -p "$dest"
status="$(run_gate "$dest" STUB_EARLY_EXIT=5)"
if [[ "$status" == '1' ]]; then
  pass 'delegated early exit fails closed (exit 1)'
else
  fail 'delegated early exit' "expected exit 1, got $status"
fi
if [[ ! -e "$dest/current" ]]; then
  pass 'delegated early exit publishes nothing'
else
  fail 'delegated early exit' "current exists at $dest/current"
fi
if staging_in "$dest"; then
  fail 'delegated early exit' 'the staging directory survived the trap'
else
  pass 'delegated early exit removes the staging directory'
fi

# --- 2. a clean-shaped baseline, and the index proving complete coverage -----
dest="$ROOT/baseline"
mkdir -p "$dest"
status="$(run_gate "$dest")"
# Three cases (M, N and the corpus read) can never publish on a host without
# private inputs, so the honest outcome is 3, not 0.
if [[ "$status" == '3' ]]; then
  pass 'a run with skips exits 3, not 0'
else
  fail 'baseline' "expected exit 3, got $status; see $dest.log"
fi
index="$dest/current/$INDEX_NAME"
if [[ -f "$index" ]]; then
  pass 'baseline publishes an index under current/'
else
  fail 'baseline' "no index at $index"
fi
expected_cases > "$ROOT/expected-cases.txt"
if [[ -f "$index" ]] && python3 - "$index" "$ROOT/expected-cases.txt" <<'PY'
import json
import re
import sys

index = json.load(open(sys.argv[1], encoding="utf-8"))
expected = {line.strip() for line in open(sys.argv[2], encoding="utf-8") if line.strip()}

# An artifact may carry a fragment suffix; the case that owns it is unsuffixed.
published = {re.sub(r"_[0-9]{3}$", "", a["series"]) for a in index["artifacts"]}
known = {k["case"] for k in index["known_failures"]}
skipped = {s["case"] for s in index["skips"]}

overlap = (published & known) | (published & skipped) | (known & skipped)
assert not overlap, f"a case reported two outcomes: {sorted(overlap)}"
covered = published | known | skipped
assert covered == expected, (
    f"missing: {sorted(expected - covered)}; unexpected: {sorted(covered - expected)}"
)
assert index["clean"] is False, "skips present but clean is not false"
assert index["binary"]["explicit"] is True
assert re.fullmatch(r"[0-9a-f]{64}", index["binary"]["sha256"])
assert all(re.fullmatch(r"[0-9a-f]{64}", a["sha256"]) for a in index["artifacts"])
assert {s["reason"] for s in index["skips"]} <= {
    "private_input_missing",
    "series_not_regenerable",
}
PY
then
  pass 'the index accounts for every expected case exactly once'
else
  fail 'coverage' 'the index does not prove complete coverage'
fi

# Relative executable paths must survive P3's `(cd "$WORK")`, and both
# delegated generator modes must still publish their outputs.
dest="$ROOT/relative-paths"
mkdir -p "$dest"
status="$(run_gate_relative_paths "$dest")"
if [[ "$status" == '3' ]] \
  && python3 - "$dest/current/$INDEX_NAME" <<'PY'
import json
import sys

index = json.load(open(sys.argv[1], encoding="utf-8"))
series = {artifact["series"] for artifact in index["artifacts"]}
assert "P3_compare_readonly" in series
assert "A1" in series
assert "O_official_hwp" in series
PY
then
  pass 'relative binary and delegated paths survive P3 and publish outputs'
else
  fail 'relative paths' "expected exit 3 with P3 and delegated outputs, got $status"
fi

receipts="$dest/current/receipts"
if [[ -d "$receipts" && ! -L "$receipts" && -z "$(ls -A "$receipts")" ]]; then
  pass 'receipts/ is a fresh empty directory, not a symlink'
else
  fail 'receipts' "not a fresh empty directory: $receipts"
fi
if grep -q '"require_artifact_sha256": true' "$dest/current"/*.policy.json; then
  pass 'each emitted policy binds its receipt to the artifact hash'
else
  fail 'policy' 'require_artifact_sha256 missing from the emitted policies'
fi

# --- 3. a failed rerun leaves the previous generation untouched --------------
before_target="$(readlink "$dest/current")"
before_files="$(served_files "$dest")" || before_files=''
status="$(run_gate "$dest" STUB_EARLY_EXIT=3)"
after_target="$(readlink "$dest/current")"
if [[ "$status" == '1' && "$before_target" == "$after_target" ]] \
  && serves_same_files "$dest" "$before_files"; then
  pass 'a failed rerun leaves the previous generation byte-identical'
else
  fail 'failed rerun' "status=$status target $before_target -> $after_target, files: $(diff <(echo "$before_files") <(served_files "$dest") | head -4)"
fi
# The comparison itself has to see one changed and one missing file that is not the index.
cp -RP "$dest" "$ROOT/mutated"
victim="$ROOT/mutated/current/$(cd "$dest/current/" \
  && find . -type f ! -name "$INDEX_NAME" | sort | sed -n 1p)"
seen=''
serves_same_files "$ROOT/mutated" "$before_files" || seen='unchanged '
echo 'changed' >>"$victim"
serves_same_files "$ROOT/mutated" "$before_files" || seen+='changed '
cp "$dest/${victim#"$ROOT/mutated/"}" "$victim" && serves_same_files "$ROOT/mutated" "$before_files" \
  && rm "$victim" && [[ ! -e "$victim" ]] \
  && { serves_same_files "$ROOT/mutated" "$before_files" || seen+='removed'; }
if [[ "$seen" == 'changed removed' ]]; then
  pass 'the served file comparison sees a changed and a removed file'
else
  fail 'served file comparison' "differences seen for: $seen"
fi
if staging_in "$dest"; then
  fail 'failed rerun' 'a staging directory was left behind'
else
  pass 'a failed rerun leaves no staging directory'
fi
generations="$(find "$dest" -maxdepth 1 -type d -name 'gen-*' | wc -l | tr -d ' ')"
if [[ "$generations" == '1' ]]; then
  pass 'a failed rerun creates no second generation'
else
  fail 'failed rerun' "expected 1 generation, found $generations"
fi

# --- 3b. a second publication moves `current` ---------------------------------
# `mv -f link current` follows the old link and drops the new one inside the old generation.
echo 'observed' >"$dest/current/receipts/kept.txt"
sleep 1 # a generation is named by the second
status="$(run_gate "$dest")"
after_target="$(readlink "$dest/current")"
# From inside: `-path` takes a pattern, and the path of the temporary directory can hold a bracket.
stray="$(cd "$dest" && find . -type l ! -path ./current | wc -l | tr -d ' ')"
if [[ "$status" == '3' && "$before_target" != "$after_target" \
  && -f "$dest/current/$INDEX_NAME" && "$stray" == '0' \
  && -f "$dest/${before_target%/}/receipts/kept.txt" ]]; then
  pass 'a second publication moves current and keeps the previous generation'
else
  fail 'second publication' "status=$status target $before_target -> $after_target, stray links $stray"
fi

# --- 3c. a command that fails around the publication --------------------------
# Each case puts one stub first in PATH. Permissions cannot do it: they do not stop root.
# $real is the replaced command, $calls the number of this call.
stubs=0
stub_command() { # name, shell code that runs before the real command
  STUB_DIR="$STUBS/$1-$((stubs += 1))"
  mkdir -p "$STUB_DIR"
  cat >"$STUB_DIR/$1" <<STUB
#!/usr/bin/env bash
real=$(printf '%q' "$(command -v "$1")")
calls=\$((\$(cat "\${0%/*}/calls" 2>/dev/null || echo 0) + 1))
echo "\$calls" >"\${0%/*}/calls"
$2
exec "\$real" "\$@"
STUB
  chmod +x "$STUB_DIR/$1"
}
# Stub code that runs when the name of an operand matches. Only the last path component counts: the
# temporary directory can have any name.
on_entry() { # pattern, shell code
  printf 'for entry; do case "${entry##*/}" in %s) %s ;; esac; done' "$1" "$2"
}
# A destination with one published generation and a receipt in it.
published_destination() { # name
  late="$ROOT/$1"
  mkdir -p "$late"
  run_gate "$late" >/dev/null
  first="$(readlink "$late/current")"
  first="${first%/}"
  echo 'observed' >"$late/current/receipts/kept.txt"
  first_files="$(served_files "$late")" || first_files=''
  sleep 1
}
generations_in() { find "$1" -mindepth 1 -maxdepth 1 -name 'gen-*' | wc -l | tr -d ' '; }
# Exit 1: `current` and its receipts stay and nothing is left over.
nothing_published() { # title, status
  local extra
  extra="$(find "$late" -mindepth 1 -maxdepth 1 ! -name current ! -name "$first" | wc -l | tr -d ' ')"
  if [[ "$2" == '1' && "$(readlink "$late/current")" == "$first" \
    && "$first_files" == *receipts/kept.txt* && "$extra" == '0' ]] \
    && serves_same_files "$late" "$first_files" \
    && grep -F 'could not be switched; nothing was published' "$late.log" >/dev/null; then
    pass "$1"
  else
    fail "$1" "status=$2 current=$(readlink "$late/current") leftovers=$extra"
  fi
}

# The helper that switches is the one python3 call whose last argument is `current`.
published_destination swap
stub_command python3 'if [[ "${!#}" == */current ]]; then exit 1; fi'
nothing_published 'a switch that never starts publishes nothing' \
  "$(run_gate "$late" PATH="$STUB_DIR:$PATH")"
stub_command python3 'if [[ "${!#}" == */current ]]; then
  args=("$@"); n=$#
  mv "${args[n-3]}" "${args[n-2]}"
  ln -s stray "${args[n-2]}/.current"
  exit 1
fi'
nothing_published 'a switch that fails half way leaves no generation and no link' \
  "$(run_gate "$late" PATH="$STUB_DIR:$PATH")"

# The same half way failure, with `current` readable only once: that look decides both the
# status and the removal.
patched="$ROOT/one-look-gate.sh"
sed 's/^serves() {$/&\
  LOOKUPS=$((${LOOKUPS:-0} + 1)); [[ "$LOOKUPS" -lt 2 ]] || return 2/' "$GATE" >"$patched"
sleep 1
status=0
env PATH="$STUB_DIR:$PATH" HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" HWP_REGRESSION_REPO="$REPO" \
  bash "$patched" "$late" >"$late.log" 2>&1 || status=$?
if cmp -s "$GATE" "$patched"; then
  fail 'one look at current' 'the line this check changes is not in the script'
else
  nothing_published 'a failed switch leaves no generation when a later look fails' "$status"
fi

# `Current` on a volume that ignores case: the listing alone does not prove an absence.
patched="$ROOT/spelling-gate.sh"
sed 's/^  \[\[ "$CURRENT" -ef "$1" \]\] && return 0$/  false \&\& return 0/
s/os\.listdir(sys\.argv\[1\])/["Current"]/' "$GATE" >"$patched"
published_destination spelling
status=0
env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" HWP_REGRESSION_REPO="$REPO" \
  bash "$patched" "$late" >"$late.log" 2>&1 || status=$?
if [[ "$(diff "$GATE" "$patched" | grep -c '^>')" != '2' ]]; then
  fail 'spelling of current' 'a line this check changes is not in the script'
elif [[ "$status" == '4' && -f "$late/current/$INDEX_NAME" \
  && -f "$late/$first/receipts/kept.txt" ]]; then
  pass 'a current listed in another case is not taken for absent'
else
  fail 'spelling of current' "status=$status current=$(readlink "$late/current")"
fi

published_destination swap-reported
stub_command python3 'if [[ "${!#}" == */current ]]; then "$real" "$@"; exit 1; fi'
status="$(run_gate "$late" PATH="$STUB_DIR:$PATH")"
second="$(readlink "$late/current")"
if [[ "$status" == '3' && "$second" != "$first" && -f "$late/current/$INDEX_NAME" \
  && -f "$late/$first/receipts/kept.txt" ]] \
  && grep -F 'the switch reported status 1' "$late.log" >/dev/null; then
  pass 'a switch that took effect counts although its helper failed'
else
  fail 'late helper failure' "status=$status target $first -> $second"
fi

# No answer about `current`: 4, and every generation stays.
sleep 1
stub_command python3 'if [[ "${!#}" == */current ]]; then
  "$real" "$@"; rm "${!#}"; ln -s gen-missing "${!#}"; exit 0
fi'
before="$(generations_in "$late")"
status="$(run_gate "$late" PATH="$STUB_DIR:$PATH")"
if [[ "$status" == '4' && "$(generations_in "$late")" == "$((before + 1))" ]] \
  && grep -F 'cannot confirm which generation' "$late.log" >/dev/null; then
  pass 'an unresolvable current after the switch exits 4 and removes no generation'
else
  fail 'unresolvable current' "status=$status generations $before -> $(generations_in "$late")"
fi
# The next run finds that dangling link: it publishes, but cannot know what to prune.
sleep 1
status="$(run_gate "$late")"
if [[ "$status" == '3' && -f "$late/current/$INDEX_NAME" \
  && "$(generations_in "$late")" == "$((before + 2))" ]] \
  && grep -F 'no old generation was removed' "$late.log" >/dev/null; then
  pass 'a dangling current before the run is replaced and nothing is pruned'
else
  fail 'dangling current' "status=$status generations $before -> $(generations_in "$late")"
fi

# An interrupted first publication leaves generations and no link. Any of them may hold receipts.
published_destination unlinked
rm "$late/current"
mkdir "$late/gen-00000000T000000Z"
status="$(run_gate "$late")"
if [[ "$status" == '3' && -f "$late/current/$INDEX_NAME" && "$(generations_in "$late")" == '3' \
  && -f "$late/$first/receipts/kept.txt" ]] \
  && grep -F 'no old generation was removed' "$late.log" >/dev/null; then
  pass 'generations without a current link are all kept'
else
  fail 'absent current' "status=$status generations $(generations_in "$late")"
fi

# A failed look at the two directories reads as "not the same one" in the shell.
published_destination lookup
patched="$ROOT/lookup-gate.sh"
sed 's/^  \[\[ "$CURRENT" -ef "$1" \]\] && return 0$/  false \&\& return 0/' "$GATE" >"$patched"
status=0
env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" HWP_REGRESSION_REPO="$REPO" \
  bash "$patched" "$late" >"$late.log" 2>&1 || status=$?
if cmp -s "$GATE" "$patched"; then
  fail 'failed lookup' 'the line this check breaks is not in the script'
elif [[ "$status" == '4' && "$(readlink "$late/current")" != "$first" \
  && -f "$late/current/$INDEX_NAME" && -f "$late/$first/receipts/kept.txt" ]]; then
  pass 'a failed lookup of current exits 4 and removes no generation'
else
  fail 'failed lookup' "status=$status current=$(readlink "$late/current")"
fi

# Every look at `current` failing at once is not the same as `current` being absent.
published_destination unreadable
patched="$ROOT/unreadable-gate.sh"
# The name is longer than any file system takes, so -ef, -L and -e all fail.
sed 's/^serves() {$/&\
  local CURRENT="$DEST\/$(printf "%0300d" 0)\/current"/' "$GATE" >"$patched"
status=0
# An `ls` that colors or quotes every name must not make the link look absent either.
stub_command ls '"$real" "$@" | sed "s/.*/\"&\"/"; exit'
env PATH="$STUB_DIR:$PATH" HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" HWP_REGRESSION_REPO="$REPO" \
  bash "$patched" "$late" >"$late.log" 2>&1 || status=$?
if cmp -s "$GATE" "$patched"; then
  fail 'unreadable current' 'the line this check changes is not in the script'
elif [[ "$status" == '4' && "$(readlink "$late/current")" != "$first" \
  && -f "$late/current/$INDEX_NAME" && -f "$late/$first/receipts/kept.txt" ]]; then
  pass 'a current that cannot be looked up exits 4 and removes no generation'
else
  fail 'unreadable current' "status=$status current=$(readlink "$late/current")"
fi

# The status is about `current`, not about whoever reads the output.
late="$ROOT/reader"
mkdir -p "$late"
env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" \
  bash "$GATE" "$late" 2>"$late.log" | head -n 4 >/dev/null
status="${PIPESTATUS[0]}"
if [[ "$status" == '3' && -f "$late/current/$INDEX_NAME" ]]; then
  pass 'a reader that stops early does not change the status'
else
  fail 'early reader' "expected exit 3, got $status"
fi

# Every progress line is refused, from the first one on.
late="$ROOT/closed-output"
mkdir -p "$late"
status=0
env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" \
  bash "$GATE" "$late" >&- 2>"$late.log" || status=$?
if [[ "$status" == '3' && -f "$late/current/$INDEX_NAME" ]]; then
  pass 'progress that nobody can read does not end the run'
else
  fail 'closed output' "expected exit 3, got $status"
fi

late="$ROOT/no-reader"
mkdir -p "$late"
mkfifo "$ROOT/diagnostics"
command cat "$ROOT/diagnostics" >/dev/null &
reader_pid=$!
stub_command python3 'if [[ "${!#}" == */current ]]; then
  "$real" "$@"; rm "${!#}"; ln -s gen-missing "${!#}"
  kill -9 '"$reader_pid"'
  sleep 0.5
  exit 0
fi'
status=0
env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" PATH="$STUB_DIR:$PATH" \
  bash "$GATE" "$late" >"$late.log" 2>"$ROOT/diagnostics" || status=$?
wait "$reader_pid" 2>/dev/null || true
if [[ "$status" == '4' && "$(generations_in "$late")" == '1' ]]; then
  pass 'an unknown publication exits 4 although nobody reads the diagnostics'
else
  fail 'lost diagnostics' "status=$status generations $(generations_in "$late")"
fi

# Names from a failed command must not decide what is deleted, first publication included.
for tool in basename readlink; do
  if [[ "$tool" == basename ]]; then
    stub_command basename "$(on_entry 'gen-*' 'exit 1')"
  else
    stub_command readlink 'if ((calls >= 2)); then exit 1; fi'
  fi
  for start in empty published; do
    if [[ "$start" == published ]]; then
      published_destination "$tool-$start"
      rm -f "$STUB_DIR/calls"
    else
      late="$ROOT/$tool-$start"
      first=''
      mkdir -p "$late"
      echo 1 >"$STUB_DIR/calls" # the check of an existing link does not run here
    fi
    status="$(run_gate "$late" PATH="$STUB_DIR:$PATH")"
    if [[ "$status" == '3' && -f "$late/current/$INDEX_NAME" ]] \
      && [[ -z "$first" || -f "$late/$first/receipts/kept.txt" ]] \
      && [[ "$(readlink "$late/current")" != "$first" ]]; then
      pass "a failing $tool deletes no served generation ($start destination)"
    else
      fail "failing $tool ($start)" "status=$status first=$first current=$(readlink "$late/current")"
    fi
  done
done

published_destination prune
mkdir "$late/gen-00000000T000000Z"
stub_command rm "$(on_entry 'gen-00000000T000000Z' 'exit 1')"
status="$(run_gate "$late" PATH="$STUB_DIR:$PATH")"
if [[ "$status" == '3' && "$(readlink "$late/current")" != "$first" \
  && -f "$late/current/$INDEX_NAME" && -f "$late/$first/receipts/kept.txt" ]] \
  && grep -F 'gen-00000000T000000Z could not be removed' "$late.log" >/dev/null; then
  pass 'a failed prune warns and keeps the status of the publication'
else
  fail 'failed prune' "status=$status target $first -> $(readlink "$late/current")"
fi
sleep 1
status="$(run_gate "$late")"
if [[ "$status" == '3' && ! -e "$late/gen-00000000T000000Z" && "$(generations_in "$late")" == '2' ]]; then
  pass 'a prune keeps the new generation and the one before it'
else
  fail 'prune' "status=$status generations $(generations_in "$late")"
fi

# A lookup that first fails while pruning, after one old generation was cleared for removal.
published_destination late-unreadable
mkdir "$late/gen-00000000T000000Z" "$late/gen-00000000T000001Z"
patched="$ROOT/late-unreadable-gate.sh"
sed 's/^serves() {$/&\
  LOOKUPS=$((${LOOKUPS:-0} + 1)); [[ "$LOOKUPS" -lt 3 ]] || return 2/' "$GATE" >"$patched"
status=0
env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" HWP_REGRESSION_REPO="$REPO" \
  bash "$patched" "$late" >"$late.log" 2>&1 || status=$?
if cmp -s "$GATE" "$patched"; then
  fail 'late unreadable current' 'the line this check changes is not in the script'
elif [[ "$status" == '4' && "$(generations_in "$late")" == '4' ]]; then
  pass 'a lookup that fails while pruning exits 4 and removes no generation'
else
  fail 'late unreadable current' "status=$status generations $(generations_in "$late")"
fi

# A type lookup that fails makes no generation, so nothing is chosen as the previous one or removed.
published_destination no-type
mkdir "$late/gen-00000000T000000Z"
stub_command find "$(on_entry 'gen-*' 'exit 1')"
status="$(run_gate "$late" PATH="$STUB_DIR:$PATH")"
if [[ "$status" == '3' && "$(generations_in "$late")" == '3' \
  && -f "$late/$first/receipts/kept.txt" ]] \
  && grep -F 'could not be checked; they were kept' "$late.log" >/dev/null; then
  pass 'a failed type lookup removes no generation and says so'
else
  fail 'failed type lookup' "status=$status generations $(generations_in "$late")"
fi

# Only what the script published is a generation: not a link beside it, not a folder of the owner.
published_destination foreign
ln -s current "$late/gen-latest"
# This one has a generation's name and sorts after the real one.
ln -s current "$late/gen-99990101T000000Z"
mkdir "$late/gen-drafts" "$late/gen-00000000T000000Z"
echo 'mine' >"$late/gen-drafts/note.txt"
ln -s gen-drafts "$late/gen-00000000T000001Z"
mkdir "$late/gen-20250101t120000z"
printf '%s\n' 'shopt -s nocasematch nocaseglob' 'find() { command find -L "$@"; }' >"$ROOT/shell-env"
status="$(run_gate "$late" "${shell_env[@]}")"
if [[ "$status" == '3' && "$(readlink "$late/current")" != "$first" \
  && -f "$late/$first/receipts/kept.txt" ]]; then
  pass 'a link to current does not hide the previous generation'
else
  fail 'alias of current' "status=$status previous generation $first: $(ls "$late" | tr '\n' ' ')"
fi
if [[ -f "$late/gen-drafts/note.txt" && -L "$late/gen-latest" \
  && -L "$late/gen-99990101T000000Z" \
  && -L "$late/gen-00000000T000001Z" && -d "$late/gen-20250101t120000z" \
  && ! -e "$late/gen-00000000T000000Z" ]]; then
  pass 'a prune leaves gen-* entries the script did not create'
else
  fail 'foreign gen-* entry' "left: $(ls "$late" | tr '\n' ' ')"
fi

# A folder of the owner that `current` serves is no generation before the new one.
published_destination owner-current
mkdir "$late/gen-00000000T000000Z"
mv "$late/$first" "$late/gen-drafts"
rm "$late/current"
ln -s gen-drafts "$late/current"
status="$(run_gate "$late")"
if [[ "$status" == '3' && -d "$late/gen-00000000T000000Z" \
  && -f "$late/gen-drafts/receipts/kept.txt" ]] \
  && grep -F 'no old generation was removed' "$late.log" >/dev/null; then
  pass 'a run after a current that serves another folder removes nothing'
else
  fail 'current on a foreign folder' "status=$status left: $(ls "$late" | tr '\n' ' ')"
fi

# --- 3d. a destination this script cannot use ----------------------------------
# A refusal leaves no temporary directory either. The stub lists what `mktemp` made, because
# the one of macOS ignores TMPDIR.
stub_command mktemp 'made="$("$real" "$@")" || exit
echo "$made" >>"${0%/*}/made"; echo "$made"; exit'
MKTEMP_DIR="$STUB_DIR"
no_temporary_left() { # title
  local made left=0
  while IFS= read -r made; do
    [[ ! -e "$made" ]] || { left=1; rmdir "$made"; }
  done < <(cat "$MKTEMP_DIR/made" 2>/dev/null)
  if [[ "$left" -eq 0 ]]; then
    pass "$1 leaves no temporary directory"
  else
    fail "$1" 'a temporary directory was left behind'
  fi
}
# The generator stops before it writes when a directory of its own cannot be made: the only one of the
# legacy mode, and the second one of the other mode.
for broken in '1 --legacy' '1' '2'; do
  # Nothing is made, with a failure or without one, or the directory is made and a failure reported.
  for code in 1 0 made; do
    late="$ROOT/generator-${broken// /}-$code"
    refused="exit $code"
    [[ "$code" != made ]] || refused='made="$("$real" "$@")"; echo "$made" >>"${0%/*}/made"; echo "$made"; exit 1'
    stub_command mktemp "[ \"\$calls\" -lt ${broken%% *} ] || { $refused; }
made=\"\$(\"\$real\" \"\$@\")\" || exit
echo \"\$made\" >>\"\${0%/*}/made\"; echo \"\$made\"; exit"
    status=0
    env PATH="$STUB_DIR:$PATH" HWP_BIN="$STUB_HWP" bash "$REPO/tools/gen_verification_set.sh" \
      ${broken#"${broken%% *}"} "$late" >"$late.log" 2>&1 || status=$?
    left="$(while IFS= read -r made; do ls -d "$made" 2>/dev/null; done \
      < <(cat "$STUB_DIR/made" 2>/dev/null))"
    if [[ "$status" == '1' && -z "$(ls -A "$late")" && -z "$left" ]] \
      && grep -F '남은 공간과 폴더 권한을 확인하세요' "$late.log" >/dev/null; then
      pass "the generator stops without directory $broken (mktemp: $code)"
    else
      fail "generator without directory $broken ($code)" "status=$status left: $left"
    fi
  done
done
late="$ROOT/no-staging"
mkdir -p "$late"
stub_command mkdir "$(on_entry '.staging-*' 'exit 1')"
status="$(run_gate "$late" PATH="$STUB_DIR:$MKTEMP_DIR:$PATH")"
if [[ "$status" == '2' && -z "$(ls -A "$late")" ]] \
  && grep -F 'choose a directory you can write to' "$late.log" >/dev/null; then
  pass 'a destination that takes no new directory is refused with exit 2'
else
  fail 'no staging' "expected exit 2, got $status"
fi
no_temporary_left 'a destination that takes no new directory'
stub_command mkdir "$(on_entry '.staging-*' '"$real" "$@"; exit 1')"
status="$(run_gate "$late" PATH="$STUB_DIR:$PATH")"
if [[ "$status" == '2' && -z "$(ls -A "$late")" ]]; then
  pass 'a mkdir that fails after it made the directory leaves nothing behind'
else
  fail 'late mkdir failure' "status=$status left: $(ls -A "$late" | tr '\n' ' ')"
fi

# The refusal cannot be written here: stderr is open for reading only.
status=0
env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" PATH="$STUB_DIR:$PATH" \
  bash "$GATE" "$late" >/dev/null 2</dev/null || status=$?
if [[ "$status" == '2' && -z "$(ls -A "$late")" ]]; then
  pass 'a refusal that cannot be written still exits 2'
else
  fail 'unwritable refusal' "expected exit 2, got $status"
fi

# A pipe whose reader has gone away: descriptor 6 writes to it, and nothing reads.
mkfifo "$ROOT/gone-reader"
exec 7<>"$ROOT/gone-reader"
exec 6>"$ROOT/gone-reader" 7>&-
for refused in "$late" "$ROOT/no-staging.log/below"; do # refused by its staging and by its mkdir
  status=0
  env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" PATH="$STUB_DIR:$PATH" \
    bash "$GATE" "$refused" >/dev/null 2>&6 || status=$?
  if [[ "$status" == '2' && -z "$(ls -A "$late")" ]]; then
    pass "a refusal of ${refused##*/} to a reader that has gone away still exits 2"
  else
    fail "refusal of ${refused##*/} to a closed pipe" "expected exit 2, got $status"
  fi
done

# Without HWP_CERT_FONT_DIR the run warns about the fonts before it generates anything.
late="$ROOT/gone-diagnostics"
mkdir -p "$late"
status=0
env -u HWP_CERT_FONT_DIR HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" \
  bash "$GATE" "$late" >"$late.log" 2>&6 || status=$?
if [[ "$status" == '3' && -f "$late/current/$INDEX_NAME" ]]; then
  pass 'a warning to a reader that has gone away does not end the run'
else
  fail 'warning to a closed pipe' "expected exit 3, got $status"
fi
exec 6>&-

mkfifo "$ROOT/pipe-destination"
exec 8<>"$ROOT/pipe-destination" # an open for reading would wait for a writer
echo 'mine' >"$ROOT/file-destination"
for kind in pipe file; do
  status="$(run_gate "$ROOT/$kind-destination")"
  if [[ "$status" == '2' ]] && grep -F 'not a directory' "$ROOT/$kind-destination.log" >/dev/null; then
    pass "a $kind as the destination is refused with exit 2"
  else
    fail "$kind destination" "expected exit 2, got $status"
  fi
done
exec 8>&-

# The open of the lock is where this one fails. In POSIX mode a failed `exec` ends the shell.
dest="$ROOT/gone-before-lock"
stub_command shasum 'rmdir "$LOCK_TEST_DEST" 2>/dev/null'
status="$(run_gate "$dest" PATH="$STUB_DIR:$PATH" LOCK_TEST_DEST="$dest" POSIXLY_CORRECT=1)"
if [[ "$status" == '2' ]] && grep -F 'the destination cannot be read' "$dest.log" >/dev/null; then
  pass 'a destination that cannot be opened is refused with exit 2 in POSIX mode'
else
  fail 'unopened destination' "expected exit 2, got $status"
fi

# Options a caller's BASH_ENV turns on.
printf '%s\n' 'shopt -s nocasematch' >"$ROOT/shell-env"
mkdir "$ROOT/case-repo"
mkdir "$ROOT/CASE-REPO" 2>/dev/null || true # the same directory where case does not count
status=0
env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" "${shell_env[@]}" \
  HWP_REGRESSION_REPO="$ROOT/case-repo" bash "$GATE" "$ROOT/CASE-REPO/out" \
  >"$ROOT/case-repo.log" 2>&1 || status=$?
# Where case counts, it is another directory (#1066), and the run goes on to the generator.
refused=no
if grep -F 'outside the repository' "$ROOT/case-repo.log" >/dev/null; then refused=yes; fi
if [[ "$ROOT/case-repo" -ef "$ROOT/CASE-REPO" ]]; then
  if [[ "$status" == '2' && "$refused" == yes && ! -e "$ROOT/CASE-REPO/out" ]]; then
    pass 'nocasematch still refuses the repository in another case'
  else
    fail 'repository in another case' "expected exit 2, got $status"
  fi
elif [[ "$refused" == no && "$status" != '2' ]]; then
  pass 'nocasematch does not refuse another directory whose name differs in case'
else
  fail 'directory whose name differs in case' "refused=$refused status=$status"
fi
printf '%s\n' 'shopt -s failglob' >"$ROOT/shell-env"
# Series O comes from the real generator: its own globs match nothing on a first run either.
# The paths come from the environment: a quote in the checkout path must not break the wrapper.
printf '%s\n' '#!/usr/bin/env bash' \
  'case "$1" in --legacy) exec bash "$LEGACY_GEN" "$@" ;; esac' \
  'exec bash "$SERIES_O_GEN" "$@"' >"$ROOT/real-series-o.sh"
chmod +x "$ROOT/real-series-o.sh"
dest="$ROOT/failglob"
status="$(run_gate "$dest" "${shell_env[@]}" HWP_REGRESSION_GENERATOR="$ROOT/real-series-o.sh" \
  LEGACY_GEN="$STUB_GEN" SERIES_O_GEN="$REPO/tools/gen_verification_set.sh")"
if [[ "$status" == '3' && -L "$dest/current" ]]; then
  pass 'failglob does not stop a first run'
else
  fail 'failglob on a first run' "expected exit 3, got $status"
fi

# The generator clears the files of its own sets, the retired profile included, and no other.
late="$ROOT/kept-copy"
mkdir "$late"
for name in gaejosik.hwp gaejosik.hwpx report-copy.hwpx; do
  echo 'old' >"$late/phase-02.2-$name"
done
status=0
env "${shell_env[@]}" HWP_BIN="$STUB_HWP" bash "$REPO/tools/gen_verification_set.sh" "$late" \
  >"$late.log" 2>&1 || status=$?
if [[ "$status" == '0' && -f "$late/phase-02.2-report-copy.hwpx" && -f "$late/phase-02.2-report.hwpx" ]] \
  && ! compgen -G "$late/phase-02.2-gaejosik.*" >/dev/null; then
  pass 'the generator keeps a copy with a name of its own and removes a retired profile'
else
  fail 'generator cleanup' "status=$status left: $(ls "$late" | tr '\n' ' ')"
fi

dest="$ROOT/through"
mkdir -p "$dest/gen-run/receipts" "$dest/elsewhere"
for target in gen-run/receipts gen-run/../elsewhere; do
  ln -s "$target" "$dest/current"
  status="$(run_gate "$dest" PATH="$MKTEMP_DIR:$PATH")"
  if [[ "$status" == '2' && "$(readlink "$dest/current")" == "$target" ]] \
    && grep -F 'does not manage' "$dest.log" >/dev/null; then
    pass "a current link to $target is refused"
  else
    fail "link to $target" "status=$status current=$(readlink "$dest/current")"
  fi
  no_temporary_left "a refused link to $target"
  rm "$dest/current"
done

# A lookup that fails is no proof that `current` is absent: a file of the owner is there.
dest="$ROOT/unproven"
mkdir -p "$dest"
echo 'mine' >"$dest/current"
stub_command python3 'case "$*" in *S_ISLNK*) exit 1 ;; esac'
status="$(run_gate "$dest" PATH="$STUB_DIR:$PATH")"
if [[ "$status" == '2' && "$(cat "$dest/current")" == 'mine' ]] \
  && grep -F 'could not be checked' "$dest.log" >/dev/null; then
  pass 'a current that cannot be looked up is refused with exit 2'
else
  fail 'failed lookup of current' "status=$status"
fi

# --- 3e. one run at a time per destination -------------------------------------
dest="$ROOT/locked"
mkdir -p "$dest"
python3 -I -c '
import fcntl, os, sys, time
fcntl.flock(os.open(sys.argv[1], os.O_RDONLY), fcntl.LOCK_EX)
open(sys.argv[2], "w").close()
time.sleep(600)
' "$dest" "$ROOT/lock-held" &
holder_pid=$!
for _ in $(seq 1 400); do
  [[ -e "$ROOT/lock-held" ]] && break
  sleep 0.05
done
status="$(run_gate "$dest")"
kill -9 "$holder_pid" 2>/dev/null || true
wait "$holder_pid" 2>/dev/null || true
if [[ "$status" == '2' && -z "$(ls -A "$dest")" ]] \
  && grep -F 'another run is using this destination' "$dest.log" >/dev/null; then
  pass 'a destination in use is refused with exit 2 before anything is staged'
else
  fail 'held lock' "status=$status contents: $(ls -A "$dest" | tr '\n' ' ')"
fi

# --- 4. an interruption between staging and publish ---------------------------
# SIGKILL cannot be trapped, so the guarantee under test is not cleanup but the
# publish protocol: `current` is either absent or a complete generation. A
# half-written one would show up as an index that is missing or unparsable.
dest="$ROOT/interrupt"
mkdir -p "$dest"
env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" \
  bash "$GATE" "$dest" >"$dest.log" 2>&1 &
gate_pid=$!
for _ in $(seq 1 400); do
  staging_in "$dest" && break
  sleep 0.01
done
kill -9 "$gate_pid" 2>/dev/null || true
wait "$gate_pid" 2>/dev/null || true
if [[ ! -e "$dest/current" ]]; then
  pass 'an interruption before publish leaves no current'
elif python3 -c 'import json,sys; json.load(open(sys.argv[1]))' "$dest/current/$INDEX_NAME" 2>/dev/null; then
  pass 'an interruption after publish leaves a complete current'
else
  fail 'interrupt' "current exists without a complete index at $dest/current"
fi

# The killed run leaves no lock to clear. A command it had started may still hold the lock
# for a moment, so allow for that.
for _ in $(seq 1 100); do
  status="$(run_gate "$dest")"
  [[ "$status" == '2' ]] || break
  sleep 0.1
done
if [[ "$status" == '3' && -f "$dest/current/$INDEX_NAME" ]]; then
  pass 'a destination is usable again after its run was killed'
else
  fail 'rerun after a kill' "expected exit 3, got $status"
fi

# Debris from such an interruption must never be adopted by a later run.
dest="$ROOT/debris"
mkdir -p "$dest/.staging-19700101T000000Z.999"
printf 'not a real artifact\n' > "$dest/.staging-19700101T000000Z.999/ghost.hwpx"
status="$(run_gate "$dest")"
if [[ "$status" == '3' ]] && [[ ! -e "$dest/current/ghost.hwpx" ]]; then
  pass 'leftover staging debris is never adopted into a new generation'
else
  fail 'debris' "status=$status, ghost.hwpx present=$([[ -e "$dest/current/ghost.hwpx" ]] && echo yes || echo no)"
fi

# --- 5. an allowlisted case failing for another reason fails closed ----------
# The real table is empty whenever every case passes, so the hatch is exercised
# on a patched copy of the gate that tracks one C5 row. HWP_REGRESSION_REPO keeps
# the copy pointed at the real checkout.
GATE_TRACKED="$ROOT/gate-tracked-c5.sh"
sed "s|^KNOWN_FAILURE_ISSUES=()|KNOWN_FAILURE_ISSUES=('C5\|fidelity\|밑줄모양(3) 소실\|https://example.invalid/issues/0')|" \
  "$GATE" > "$GATE_TRACKED"
if grep -q "KNOWN_FAILURE_ISSUES=('C5" "$GATE_TRACKED"; then
  pass 'self test tracks one C5 row in a patched gate copy'
else
  fail 'patched gate' 'could not inject the C5 known-failure row'
fi
GATE_REAL="$GATE"
GATE="$GATE_TRACKED"
dest="$ROOT/wrong-reason"
mkdir -p "$dest"
status="$(run_gate "$dest" HWP_REGRESSION_REPO="$REPO" HWP_REGRESSION_ALLOW_KNOWN_FAILURES=C5 \
  STUB_C5_FAILURE='C5_밑줄모양.hwpx — 예상치 못한 새로운 실패')"
if [[ "$status" == '1' ]] && grep -q 'excluded for' "$dest.log"; then
  pass 'an allowlisted case failing for a different reason fails closed'
else
  fail 'wrong reason' "expected exit 1 naming the fingerprint mismatch, got $status"
fi

# The same case failing for the reason the table describes is excused.
dest="$ROOT/right-reason"
mkdir -p "$dest"
status="$(run_gate "$dest" HWP_REGRESSION_REPO="$REPO" HWP_REGRESSION_ALLOW_KNOWN_FAILURES=C5 \
  STUB_C5_FAILURE='C5_밑줄모양.hwpx — 점선 밑줄 밑줄모양(3) 소실')"
if [[ "$status" == '3' ]] \
  && python3 -c 'import json,sys; i=json.load(open(sys.argv[1])); assert [k for k in i["known_failures"] if k["case"] == "C5" and k["stage"] == "fidelity"]' \
    "$dest/current/$INDEX_NAME"; then
  pass 'the tracked failure is excused and recorded with its stage'
else
  fail 'right reason' "expected exit 3 with a C5 known_failure row, got $status"
fi

# An id nobody tracks is refused before anything is generated.
dest="$ROOT/unknown-id"
mkdir -p "$dest"
status="$(run_gate "$dest" HWP_REGRESSION_REPO="$REPO" HWP_REGRESSION_ALLOW_KNOWN_FAILURES=Z9)"
if [[ "$status" == '2' && ! -e "$dest/current" ]]; then
  pass 'an untracked case id is refused with exit 2'
else
  fail 'unknown id' "expected exit 2, got $status"
fi
GATE="$GATE_REAL"

# With the real (empty) table, no id at all may be excluded.
dest="$ROOT/empty-table"
mkdir -p "$dest"
status="$(run_gate "$dest" HWP_REGRESSION_ALLOW_KNOWN_FAILURES=C5)"
if [[ "$status" == '2' && ! -e "$dest/current" ]] && grep -q '(none)' "$dest.log"; then
  pass 'the real table tracks no case, so every exclusion is refused'
else
  fail 'empty table' "expected exit 2 naming an empty table, got $status"
fi

# --- 6. an unmanaged publish target is refused ------------------------------
dest="$ROOT/symlinked"
mkdir -p "$dest" "$ROOT/elsewhere"
ln -s "$ROOT/elsewhere" "$dest/current"
status="$(run_gate "$dest")"
if [[ "$status" == '2' && "$(readlink "$dest/current")" == "$ROOT/elsewhere" ]]; then
  pass 'a current symlink aimed outside the destination is rejected'
else
  fail 'symlinked current' "expected exit 2 with the symlink untouched, got $status"
fi

dest="$ROOT/real-dir"
mkdir -p "$dest/current"
printf 'someone elses file\n' > "$dest/current/keep.txt"
status="$(run_gate "$dest")"
if [[ "$status" == '2' && -f "$dest/current/keep.txt" ]]; then
  pass 'a real directory at current is rejected, not merged into'
else
  fail 'real dir current' "expected exit 2 with the directory untouched, got $status"
fi

# --- 7. the destination guard still refuses the repository -------------------
status=0
env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" \
  bash "$GATE" "$REPO" >/dev/null 2>&1 || status=$?
if [[ "$status" == '2' ]]; then
  pass 'the repository root is refused as a destination'
else
  fail 'dest guard' "expected exit 2, got $status"
fi

# refused_destination <name of the case> <repository> <destination> <words of the message>
# Nothing may be created, and no traceback may be printed.
refused_destination() {
  local status=0 before after
  before="$(cd "$ROOT" && find . -path ./stubs -prune -o -print 2>/dev/null | sort)" || true
  env HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" HWP_REGRESSION_REPO="$2" \
    bash "$GATE" "$3" >"$ROOT/refused.log" 2>&1 || status=$?
  after="$(cd "$ROOT" && find . -path ./stubs -prune -o -print 2>/dev/null | sort)" || true
  if [[ "$status" == '2' && "$before" == "$after" ]] \
    && grep -F "$4" "$ROOT/refused.log" >/dev/null \
    && ! grep -F 'Traceback' "$ROOT/refused.log" >/dev/null; then
    pass "$1 is refused as a destination"
  else
    fail "$1" "status=$status $(tail -1 "$ROOT/refused.log")"
  fi
}
: >"$ROOT/refused.log"
newline=$'\n'
inside="$ROOT/CheckOut"
mkdir -p "$inside/scripts" "$inside$newline" "$ROOT/locked"
ln -s CheckOut "$ROOT/to-checkout"
ln -s "CheckOut$newline" "$ROOT/to-newline"
ln -s missing "$ROOT/to-nowhere"
ln -s to-itself "$ROOT/to-itself"
ln -s locked "$ROOT/to"$'\t'"locked"
ln -s ../CheckOut "$ROOT/locked/link"

outside='must be outside the repository'
unchecked='the destination cannot be checked'
refused_destination 'a new directory in the repository' "$inside" "$inside/scripts/new/set" "$outside"
refused_destination 'a link to the repository' "$inside" "$ROOT/to-checkout/new" "$outside"
if [[ -d "$ROOT/checkout" ]]; then
  refused_destination 'the repository in another case' "$inside" "$ROOT/checkout/new" "$outside"
else
  echo 'skip the repository in another case: this volume keeps case apart'
fi
# Without its line break each of these is the repository.
refused_destination 'a name that ends with a line break' "$inside" "$inside$newline" 'line break'
refused_destination 'a link to such a name' "$inside" "$ROOT/to-newline" 'line break'
refused_destination 'a link that leads nowhere' "$inside" "$ROOT/to-nowhere/set" "$unchecked"
refused_destination 'a link to itself' "$inside" "$ROOT/to-itself" "$unchecked"
refused_destination 'a parent of a missing directory' "$inside" "$ROOT/missing/../CheckOut" "$unchecked"
refused_destination 'an unknown home directory' "$inside" '~no-such-user-here/set' "$unchecked"
refused_destination 'a name that is too long' "$inside" "$ROOT/$(printf '%0300d' 0)" "$unchecked"
refused_destination 'a name that is too long in a new directory' "$inside" \
  "$ROOT/new/set/$(printf '%0300d' 0)" 'not a directory this run can create or use'
# The directory fits the limit of the system and a name this script adds to it does not: one in it, and
# the fonts directory of a generation, which the staging directory (30 to 34 bytes) still leaves out.
mkdir "$ROOT/deep-fonts"
printf 'a font' >"$ROOT/deep-fonts/a.ttf"
limit="$(getconf PATH_MAX "$ROOT")"
deep_path() { # bytes that stay free below it
  local path bytes
  path="$(cd "$ROOT" && pwd -P)/deep"
  while bytes="$(printf '%s' "$path" | wc -c)" && [[ $((limit - bytes)) -gt 150 ]]; do
    path="$path/$(printf '%099d' 0)"
  done
  printf '%s/%s' "$path" "$(printf "%0$((limit - bytes - $1 - 1))d" 0)"
}
refused_destination 'a path with no room for the names in it' "$inside" "$(deep_path 6)" \
  'current could not be checked'
HWP_CERT_FONT_DIR="$ROOT/deep-fonts" refused_destination 'a path with no room for the fonts' \
  "$inside" "$(deep_path 36)" 'the fonts cannot be copied into the destination'
refused_destination 'a link with a tab in its name' "$inside" "$ROOT/to"$'\t'"locked" 'tab or a line break'
refused_destination 'a parent of a file' "$inside" "$ROOT/refused.log/../new" "$unchecked"
refused_destination 'a name with a tab' "$inside" "$ROOT/a"$'\t'"b/set" 'tab or a line break'
chmod 000 "$ROOT/locked"
if ls "$ROOT/locked/" >/dev/null 2>&1; then
  echo 'skip a link that cannot be looked up: this user can read every directory'
else
  refused_destination 'a link that cannot be looked up' "$inside" "$ROOT/locked/link/new" "$unchecked"
fi
chmod 755 "$ROOT/locked"
mkdir -m 311 "$ROOT/unlisted"
if ls "$ROOT/unlisted" >/dev/null 2>&1; then
  echo 'skip a repository that cannot be listed: this user can read every directory'
else
  refused_destination 'a repository that cannot be listed' "$ROOT/unlisted" "$ROOT/new" \
    'the repository root cannot be read'
fi
refused_destination 'a destination for a repository that is gone' "$ROOT/gone-repo" "$ROOT/new" \
  'the repository root cannot be read'

# Without a binary the run ends after it made the destination.
status=0
env HWP_BIN="$ROOT/no-binary" HWP_REGRESSION_GENERATOR="$STUB_GEN" HWP_REGRESSION_REPO="$inside" \
  bash "$GATE" "$ROOT/new/set" >"$ROOT/refused.log" 2>&1 || status=$?
if [[ "$status" == '2' && ! -e "$ROOT/new" ]]; then
  pass 'a run without a binary leaves no new destination behind'
else
  fail 'new destination without a binary' "status=$status $(tail -1 "$ROOT/refused.log")"
fi

# A directory that cannot be removed again is named, after the reason of the refusal.
stub_command rmdir 'exit 1'
status=0
env PATH="$STUB_DIR:$PATH" HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" \
  HWP_REGRESSION_REPO="$inside" \
  bash "$GATE" "$ROOT/kept/$(printf '%0300d' 0)" >"$ROOT/refused.log" 2>&1 || status=$?
if [[ "$status" == '2' ]] \
  && grep -F 'not a directory this run can create or use' "$ROOT/refused.log" >/dev/null \
  && grep -F 'kept and cannot remove it' "$ROOT/refused.log" >/dev/null; then
  pass 'a new directory that cannot be removed is named'
else
  fail 'new directory that cannot be removed' "status=$status $(tail -1 "$ROOT/refused.log")"
fi
rmdir "$ROOT/kept"

# `cd` prints the directory that CDPATH led it to, which must not become a part of the root.
cp "$GATE" "$inside/scripts/gate.sh"
status=0
(cd "$inside" && env -u HWP_REGRESSION_REPO HWP_BIN="$STUB_HWP" \
  HWP_REGRESSION_GENERATOR="$STUB_GEN" CDPATH=. \
  bash scripts/gate.sh ./new) >"$ROOT/refused.log" 2>&1 || status=$?
if [[ "$status" == '2' && ! -e "$inside/new" ]] && grep -F "$outside" "$ROOT/refused.log" >/dev/null; then
  pass 'the repository is refused with CDPATH set'
else
  fail 'CDPATH' "status=$status $(tail -1 "$ROOT/refused.log")"
fi

# The checkout whose name ends with a line break is not the one without it.
mkdir "$inside$newline/scripts"
cp "$GATE" "$inside$newline/scripts/gate.sh"
status=0
env -u HWP_REGRESSION_REPO HWP_BIN="$STUB_HWP" HWP_REGRESSION_GENERATOR="$STUB_GEN" \
  bash "$inside$newline/scripts/gate.sh" "$inside$newline/new" >"$ROOT/refused.log" 2>&1 || status=$?
if [[ "$status" == '2' && ! -e "$inside$newline/new" ]] \
  && grep -F 'repository root ends with a line break' "$ROOT/refused.log" >/dev/null; then
  pass 'a checkout whose name ends with a line break is refused'
else
  fail 'checkout with a line break' "status=$status $(tail -1 "$ROOT/refused.log")"
fi

# --- 8. the certification font manifest --------------------------------------
# Without HWP_CERT_FONT_DIR the run says so loudly and the index records "none",
# so a fontless set cannot pass as one certified against real fonts.
if grep -q 'WARNING: HWP_CERT_FONT_DIR is not set' "$ROOT/baseline.log" \
  && python3 - "$ROOT/baseline/current" "$INDEX_NAME" <<'PY'
import glob
import json
import os
import sys

gen, index_name = sys.argv[1:3]
assert json.load(open(os.path.join(gen, index_name)))["font_manifest"] == "none"
assert not os.path.exists(os.path.join(gen, "fonts"))
for policy in glob.glob(os.path.join(glob.escape(gen), "*.policy.json")):
    assert "manifest" not in json.load(open(policy))["document"]["fonts"]
PY
then
  pass 'without HWP_CERT_FONT_DIR the run warns and records font_manifest none'
else
  fail 'no font dir' 'no stderr warning, or the index does not record font_manifest none'
fi

# Synthetic font-like bytes: the gate only copies and hashes them. A non-font
# file beside them must not be pinned.
fontdir="$ROOT/cert-fonts"
mkdir -p "$fontdir"
printf 'synthetic font b\n' > "$fontdir/b-Regular.ttf"
printf 'synthetic font a\n' > "$fontdir/a-Regular.otf"
printf 'synthetic font c\n' > "$fontdir/c[wght].ttc"
printf 'license text\n' > "$fontdir/OFL.txt"
dest="$ROOT/fonts"
mkdir -p "$dest"
status="$(run_gate "$dest" HWP_CERT_FONT_DIR="$fontdir")"
if [[ "$status" == '3' ]] && python3 - "$dest/current" "$INDEX_NAME" "$fontdir" <<'PY'
import glob
import hashlib
import json
import os
import sys

gen, index_name, source = sys.argv[1:4]
expected = [
    {"path": "fonts/" + name, "sha256": hashlib.sha256(open(os.path.join(source, name), "rb").read()).hexdigest()}
    for name in ["a-Regular.otf", "b-Regular.ttf", "c[wght].ttc"]
]
assert json.load(open(os.path.join(gen, index_name)))["font_manifest"] == expected
for pin in expected:
    copied = os.path.join(gen, pin["path"])
    assert os.path.isfile(copied) and not os.path.islink(copied)
    assert hashlib.sha256(open(copied, "rb").read()).hexdigest() == pin["sha256"]
assert sorted(os.listdir(os.path.join(gen, "fonts"))) == ["a-Regular.otf", "b-Regular.ttf", "c[wght].ttc"]
policies = glob.glob(os.path.join(glob.escape(gen), "*.policy.json"))
assert policies
for policy in policies:
    fonts = json.load(open(policy))["document"]["fonts"]
    assert fonts == {"manifest": expected, "forbid_substitution": False}, policy
PY
then
  pass 'HWP_CERT_FONT_DIR pins a sorted, sha256-correct manifest in every policy and the index'
else
  fail 'font manifest' "expected exit 3 with pinned fonts, got $status; see $dest.log"
fi

# certify refuses a manifest pinning the same bytes twice, so the gate refuses
# such a directory before generating anything.
cp "$fontdir/a-Regular.otf" "$fontdir/a-Copy.ttf"
dest="$ROOT/fonts-dup"
mkdir -p "$dest"
status="$(run_gate "$dest" HWP_CERT_FONT_DIR="$fontdir")"
if [[ "$status" == '2' && ! -e "$dest/current" ]]; then
  pass 'a font directory holding duplicate bytes is refused with exit 2'
else
  fail 'duplicate fonts' "expected exit 2 and no current, got $status"
fi
rm "$fontdir/a-Copy.ttf"

# Past certify's 128-font limit every emitted policy would be refused, so the
# gate refuses the directory instead of publishing them.
manyfonts="$ROOT/cert-fonts-many"
mkdir -p "$manyfonts"
for n in $(seq 1 129); do printf 'synthetic font %s\n' "$n" > "$manyfonts/f$n.ttf"; done
dest="$ROOT/fonts-many"
mkdir -p "$dest"
status="$(run_gate "$dest" HWP_CERT_FONT_DIR="$manyfonts")"
if [[ "$status" == '2' && ! -e "$dest/current" ]] && grep -q '128-font limit' "$dest.log"; then
  pass 'a font directory past certify limits is refused with exit 2'
else
  fail 'font limits' "expected exit 2 naming the limit, got $status"
fi

# End to end: the real binary accepts an emitted policy, snapshots the pinned
# files and reaches the fonts rule with a non-empty resolution log. The stub
# artifact is not a document, so a committed sample stands in beside a copy of
# the policy. Synthetic bytes resolve nothing; the pins being accepted is the
# point. scripts/check.sh and CI build target/debug/ahwp before this runs.
CERT_BIN="${HWP_REGRESSION_CERTIFY_BIN:-${CARGO_TARGET_DIR:-$REPO/target}/debug/ahwp}"
certdir="$ROOT/certify"
mkdir -p "$certdir"
if [[ ! -x "$CERT_BIN" ]]; then
  fail 'certify end to end' "no ahwp binary at $CERT_BIN; run cargo build -p agent-hwp first"
else
  cp -R "$ROOT/fonts/current/fonts" "$certdir/fonts"
  cp "$REPO/fixtures/samples/report-tables.hwpx" "$certdir/sample.hwpx"
  policy="$(find "$ROOT/fonts/current/" -maxdepth 1 -name '*.hwpx.policy.json' | head -1)"
  cp "$policy" "$certdir/sample.hwpx.policy.json"
  "$CERT_BIN" certify "$certdir/sample.hwpx" --policy "$certdir/sample.hwpx.policy.json" \
    --report "$certdir/report" >"$certdir.log" 2>&1 || true
  if python3 - "$certdir/report/report.json" <<'PY'
import json
import sys

report = json.load(open(sys.argv[1], encoding="utf-8"))
rules = [rule for rule in report["checks"]["rules"] if rule["id"] == "fonts"]
assert len(rules) == 1, rules
assert report["render"]["fonts"], "empty font resolution log"
PY
  then
    pass 'ahwp certify accepts an emitted policy and reaches the fonts rule'
  else
    fail 'certify end to end' "no report with a fonts rule and resolution log; see $certdir.log"
  fi
fi

if [[ "$failures" -ne 0 ]]; then
  echo "== hancom-regression self test: $failures failure(s) =="
  exit 1
fi
echo '== hancom-regression self test: OK =='
