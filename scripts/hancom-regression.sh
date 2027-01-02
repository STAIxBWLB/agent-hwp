#!/usr/bin/env bash
# Hancom acceptance-checklist regression regeneration.
#
# Regenerates every artifact docs/hancom-verification-checklist.md still
# verifies, from the release binary, into a private destination OUTSIDE this
# repository. Every artifact is gated on self-reread (ahwp cat, no warning) and
# structural validation (ahwp validate --json, valid with no warnings) before it
# is published. The sha256 index is written last, so an index file existing in
# the destination means the whole set passed.
#
# This script never creates a Hancom observation and never creates a pass
# receipt. A receipt exists only after a human opens the artifact in genuine
# Hancom Office and reports what happened.
#
# Usage:
#   scripts/hancom-regression.sh [--no-build] [destination]
#
#   --no-build  never invoke cargo; if target/release/ahwp is absent, print the
#               exact build command and exit instead of building it here.
#
# Environment:
#   HWP_BIN   run this executable instead of target/release/ahwp. An explicitly
#             supplied binary is recorded in the index with "explicit": true and
#             is exempt from the workspace-version match, because the caller has
#             taken responsibility for what it points at. With HWP_BIN unset the
#             gate uses target/release/ahwp and nothing else: a debug build has
#             different optimization and different assertion behaviour, so
#             certifying its bytes would certify something the release never
#             ships.
#   HWP_REGRESSION_ALLOW_KNOWN_FAILURES
#             comma-separated checklist case ids (for example C5,C7,H2) whose
#             failure is already tracked as a GitHub issue. A listed case that
#             fails is recorded in the index as a known_failure instead of
#             failing the run; it is still not published and still not a pass.
#             Only an id in KNOWN_FAILURE_ISSUES below may be listed, and the
#             exclusion holds only for the failure that table describes: the
#             expected stage and a stable substring of the harness's own
#             message. A listed case that fails at another stage, or with a
#             different message, fails the run closed.
#   HWP_CERT_FONT_DIR
#             directory of font files (.ttf/.otf/.ttc) that ahwp certify may
#             render with. They are copied into <generation>/fonts/ and every
#             emitted policy pins them in document.fonts.manifest (sorted paths
#             plus sha256); the index records the same list as font_manifest.
#             Unset, the run warns on stderr and records "font_manifest":
#             "none": certify then resolves every face as missing. Unrelated to
#             HWP_FONT_DIR, which this script sets for hwp5 lineseg computation.
#   HWP_REGRESSION_GENERATOR
#             path to the delegated generator (default
#             tools/gen_verification_set.sh). For the self test only.
#
# Exit status:
#   0  clean pass: every expected case published, no known failure, no skip.
#   1  nothing was published: a case failed, or the finished set could not be
#      put in place. `current` still serves what it served before.
#   2  usage or precondition error, or another run holds the destination: the
#      run never started generating.
#   3  published, but NOT a clean pass: known failures and/or skips are present
#      and the index says `"clean": false`. A caller must not read 3 as a pass.
#   4  unknown: the finished set is in the destination, but the run could not
#      confirm which generation `current` serves. No generation was removed.
set -uo pipefail
# A reader of the output that has gone away must not replace an exit status below with 141.
trap '' PIPE
# Under pipefail, `printf ... | grep -q` can read a match as a miss: grep -q exits on the
# first match, printf still writing loses its reader, and the pipeline fails (#368).
# Membership tests below let grep read all of its input (`grep ... >/dev/null`) instead.

# HWP_REGRESSION_REPO is a seam for scripts/tests/hancom-regression.sh only: it
# runs a patched copy of this file from a temporary directory and must still
# point at the real checkout. It does not widen any gate.
# With CDPATH set, `cd` would look elsewhere and print the directory.
unset CDPATH
REPO="${HWP_REGRESSION_REPO:-$(cd "$(dirname "$0")/.." && pwd)}"

NO_BUILD=false
declare -a POSITIONAL=()
while [[ $# -gt 0 ]]; do
  case "$1" in
    --no-build) NO_BUILD=true ;;
    -h|--help) sed -n '2,/^set -uo/p' "$0" | sed 's/^# \{0,1\}//;$d'; exit 0 ;;
    --) shift; POSITIONAL+=("$@"); break ;;
    -*) echo "unknown option: $1" >&2; exit 2 ;;
    *) POSITIONAL+=("$1") ;;
  esac
  shift
done
DEST="${POSITIONAL[0]:-$HOME/Documents/hwp-verification/regression}"
export HWP_FONT_DIR="$REPO/fonts"   # hwp5 synthetic lineseg computation needs it (5.1.x)

INDEX_NAME='hancom-regression-index.json'
INDEX_SCHEMA='hancom-regression-index-v1'

# --- known-failure hatch -----------------------------------------------------
# A case may be excluded only if it is in this table: the index entry has to
# name the issue that tracks it, so an exclusion is always an open defect on
# record and never a quiet allowance. Remove the row when the issue closes.
# Each row is <case>|<expected stage>|<fingerprint>|<issue>. Naming the case
# alone would excuse any failure of that case, including a new one: a crash
# during generation would be waved through under a fidelity defect's issue
# number. The stage says where the failure is allowed to happen and the
# fingerprint is a stable substring of the harness's own message, so the
# exclusion covers one known defect and nothing else. The table is empty when
# no case is excluded (every case passes fidelity); the self test injects a
# row into a patched copy to exercise the hatch.
KNOWN_FAILURE_VAR='HWP_REGRESSION_ALLOW_KNOWN_FAILURES'
KNOWN_FAILURE_ISSUES=()

# Stages a case can fail at. `fidelity` is the harness's own assertion about
# what survived the round trip; the others are the run breaking before that
# question is even reached.
# generation - the command produced nothing, or exited non-zero
# gate       - self-reread or structural validation refused the artifact
# fidelity   - the artifact exists and the harness says a feature was lost
# delegation - the delegated generator reported no outcome for the case
# coverage   - the case broke this script's own accounting rules
known_failure_spec() {
  local entry
  [[ ${#KNOWN_FAILURE_ISSUES[@]} -gt 0 ]] || return 1
  for entry in "${KNOWN_FAILURE_ISSUES[@]}"; do
    if [[ "$entry" == "$1|"* ]]; then
      printf '%s' "${entry#*|}"
      return 0
    fi
  done
  return 1
}

# Parse and validate the allow list before anything is generated: an id nobody
# tracks must stop the run, not silently widen the gate mid-way.
declare -a EXCLUDE=()
if [[ -n "${!KNOWN_FAILURE_VAR:-}" ]]; then
  IFS=',' read -r -a exclude_raw <<<"${!KNOWN_FAILURE_VAR}"
  for entry in "${exclude_raw[@]}"; do
    entry="${entry//[[:space:]]/}"
    [[ -n "$entry" ]] || continue
    if ! known_failure_spec "$entry" >/dev/null; then
      echo "$KNOWN_FAILURE_VAR: unknown case id '$entry'; only a case tracked in" >&2
      echo "KNOWN_FAILURE_ISSUES may be excluded. Tracked ids:" >&2
      if [[ ${#KNOWN_FAILURE_ISSUES[@]} -gt 0 ]]; then
        printf '  %s\n' "${KNOWN_FAILURE_ISSUES[@]%%|*}" >&2
      else
        echo '  (none)' >&2
      fi
      exit 2
    fi
    EXCLUDE+=("$entry")
  done
fi

is_excluded() {
  local id
  if [[ ${#EXCLUDE[@]} -eq 0 ]]; then
    return 1
  fi
  for id in "${EXCLUDE[@]}"; do
    [[ "$id" == "$1" ]] && return 0
  done
  return 1
}

# A line that cannot be written must not replace the status.
refuse() {
  printf '%s\n' "$@" >&2 || true
  exit 2
}

# The regenerated set is private evidence. Check the destination before creating
# it, so that the repository is rejected before anything can be written, moved or
# deleted there. The comparison is by directory and not by name: a volume that
# ignores case takes the repository in any spelling.
if [[ -z "${HWP_REGRESSION_REPO:-}" && ! "$REPO" -ef "$(dirname "$0")/.." ]]; then
  refuse "the repository root ends with a line break or cannot be read: $REPO" "Rename the checkout."
fi
command -v python3 >/dev/null 2>&1 || {
  echo "python3 is required to resolve a private regression destination" >&2
  exit 2
}
DEST="$(python3 -I -c '
import os
import sys
from pathlib import Path


def refuse(*lines):
    sys.stderr.buffer.write(b"".join(os.fsencode(line) + b"\n" for line in lines))
    sys.exit(2)


def resolve(given):
    """`given` without links. Only names that are confirmed missing may follow what exists."""
    path = os.path.join(os.getcwd(), os.path.expanduser(given))
    if given.startswith("~") and path.endswith(given):
        raise ValueError("no home directory for " + repr(given.split("/")[0]))
    missing = []
    while True:
        try:
            # Older versions of resolve() accept ".." after a file; the system does not.
            os.stat(path)
            return Path(path).resolve(strict=True).joinpath(*missing)
        except FileNotFoundError:
            path, name = os.path.split(path.rstrip("/"))
            try:
                os.lstat(os.path.join(path, name))
                raise ValueError("a link leads nowhere: " + repr(os.path.join(path, name)))
            except FileNotFoundError:
                pass
            if name == "..":
                raise ValueError("a missing directory is followed by ..")
            if name != ".":
                missing.insert(0, name)


try:
    repo = os.stat(sys.argv[1])
    os.scandir(sys.argv[1]).close()
except OSError as error:
    refuse("the repository root cannot be read: %s" % error,
           "Run scripts/hancom-regression.sh from a checkout that you can read.")
try:
    dest = resolve(sys.argv[2])
    above = []
    for folder in (dest, *dest.parents):
        try:
            above.append(folder.stat())
        except FileNotFoundError:
            pass
except (OSError, RuntimeError, ValueError) as error:
    refuse("the destination cannot be checked: %s" % error,
           "Check the path and the permissions of its parent directories, or choose a directory "
           "outside the repository that you can use.")
if any(os.path.samestat(folder, repo) for folder in above):
    refuse("regression destination must be outside the repository: %s" % dest)
# The shell drops line breaks at the end of what this prints, and would use another directory. The
# rows of the index are split at tabs and line breaks.
if any(ch in sys.argv[2] + str(dest) for ch in "\t\r\n"):
    refuse("the destination name has a tab or a line break: %r" % str(dest), "Choose another name.")
sys.stdout.buffer.write(os.fsencode(str(dest)))
' "$REPO" "$DEST")" || exit 2
# BASHOPTS or BASH_ENV can turn these on. The generation names below need exact matches and a
# scan that may find none.
shopt -u nocasematch nocaseglob failglob

# Progress for whoever reads the output. A reader that has gone away must not end the run.
# Not the echo builtin: bash 3.2 keeps text it could not write and puts it into the next $(...).
progress() {
  env printf '%s\n' "$1" || true
}
# The same for a warning after which the run goes on.
warn() {
  env printf '%s\n' "$@" >&2 || true
}

# A run that ends before it publishes takes the directories it made away again, as far as they are
# empty. The deepest one comes first.
MADE=()
# shellcheck disable=SC2329  # invoked by the EXIT traps
remove_made() {
  local folder
  for folder in ${MADE[@]+"${MADE[@]}"}; do
    rmdir "$folder" 2>/dev/null && continue
    # Another run uses it, or it is gone.
    [[ -d "$folder" && -z "$(ls -A "$folder" 2>/dev/null)" ]] || break
    warn "this run made $folder and cannot remove it. Remove it by hand."
  done
}
trap remove_made EXIT
missing=()
folder="$DEST"
while [[ ! -d "$folder" ]]; do
  missing=("$folder" ${missing[@]+"${missing[@]}"})
  folder="${folder%/*}"
  folder="${folder:-/}"
done
for folder in ${missing[@]+"${missing[@]}"}; do
  if mkdir "$folder"; then
    MADE=("$folder" ${MADE[@]+"${MADE[@]}"})
  elif [[ ! -d "$folder" ]]; then
    refuse "the destination is not a directory this run can create or use: $DEST" \
      "Choose a directory you can write to."
  fi
done

# --- binary resolution -------------------------------------------------------
# The release binary, or an executable the caller took explicit responsibility
# for. There is no debug fallback: a release gate that silently certifies a
# debug build certifies bytes the release never produces.
RELEASE_BIN="$REPO/target/release/ahwp"
BUILD_CMD="cargo build --release --locked --manifest-path $REPO/Cargo.toml"
HWP_EXPLICIT=false
HWP="${HWP_BIN:-}"
if [[ -n "$HWP" ]]; then
  HWP_EXPLICIT=true
else
  HWP="$RELEASE_BIN"
  if [[ ! -x "$HWP" ]]; then
    if [[ "$NO_BUILD" == true ]]; then
      echo "release binary missing: $RELEASE_BIN" >&2
      echo "--no-build was given; build it first with:" >&2
      echo "  $BUILD_CMD" >&2
      exit 2
    fi
    progress "Building the release binary: $BUILD_CMD"
    # shellcheck disable=SC2086  # BUILD_CMD is script-authored, word splitting is intended
    $BUILD_CMD -q || { echo "release build failed: $BUILD_CMD" >&2; exit 2; }
  fi
fi
[[ -x "$HWP" ]] || { echo "ahwp binary not found or not executable: $HWP" >&2; exit 2; }

# Absolute path, version line and content hash of the executable that produced
# the set: without them an index cannot say which build it is evidence for.
HWP_PATH="$(python3 -c 'from pathlib import Path; import sys; print(Path(sys.argv[1]).expanduser().resolve(strict=False))' "$HWP")"
# Keep every later invocation independent of directory changes (P3 runs from
# WORK so its input arguments stay relative). The resolved path is also the
# path recorded and hashed below.
HWP="$HWP_PATH"
HWP_VERSION="$("$HWP" --version 2>/dev/null | head -1)"
HWP_SHA256="$(shasum -a 256 "$HWP" | awk '{print $1}')"
[[ -n "$HWP_VERSION" && -n "$HWP_SHA256" ]] || {
  echo "could not read --version or sha256 from: $HWP_PATH" >&2
  exit 2
}
WORKSPACE_VERSION="$(awk '
  /^\[workspace\.package\]/ { in_section = 1; next }
  /^\[/                     { in_section = 0 }
  in_section && /^version[[:space:]]*=/ { gsub(/[^0-9.]/, ""); print; exit }
' "$REPO/Cargo.toml")"
if [[ "$HWP_EXPLICIT" != true && "$HWP_VERSION" != "ahwp $WORKSPACE_VERSION" ]]; then
  echo "binary version mismatch: $HWP_PATH reports '$HWP_VERSION'," >&2
  echo "but the workspace is at $WORKSPACE_VERSION. Rebuild with:" >&2
  echo "  $BUILD_CMD" >&2
  echo "or set HWP_BIN explicitly to certify a different build on purpose." >&2
  exit 2
fi
BINARY_JSON="$(python3 -c '
import json
import sys
print(json.dumps({
    "path": sys.argv[1],
    "version": sys.argv[2],
    "sha256": sys.argv[3],
    "explicit": sys.argv[4] == "true",
}))
' "$HWP_PATH" "$HWP_VERSION" "$HWP_SHA256" "$HWP_EXPLICIT")"

# One run at a time per destination, or one run could prune what another has just
# published. The lock belongs to descriptor 9, so it leaves no file behind and the
# kernel drops it once this run and every command it started have ended.
# `command` keeps a failed open from ending the shell itself in POSIX mode.
command exec 9<"$DEST" || {
  refuse "the destination cannot be read: $DEST. Check its permissions, then run again."
}
python3 -I -c '
import fcntl
import os
import sys

try:
    fcntl.flock(9, fcntl.LOCK_EX | fcntl.LOCK_NB)
except BlockingIOError:
    try:
        os.write(2, os.fsencode("another run is using this destination: " + sys.argv[1]
                                + ". Wait until it ends, or choose another destination.\n"))
    except OSError:
        pass  # The status says it too.
    sys.exit(3)
except OSError as error:
    raise SystemExit("the destination cannot be locked: %s: %s. Choose one on a local disk."
                     % (sys.argv[1], error))
' "$DEST" || {
  # The run that holds the lock may not have written anything yet: leave it its directory.
  [[ "$?" != 3 ]] || MADE=()
  exit 2
}

set -e

# --- generation directory and publish target ---------------------------------
# The whole bundle is built inside one fresh generation directory and published
# by renaming it into place and swinging a symlink. Writing artifacts straight
# into the destination made a rerun mix generations: a failure half way through
# left the previous run's artifacts beside the new ones with an index that
# described neither.
CURRENT="$DEST/current"
GEN_STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
GEN="$DEST/.staging-$GEN_STAMP.$$"
GEN_FINAL=""

# The destination must hold nothing this script does not manage. `current` is
# either absent or a relative symlink to a gen-* directory beside it; anything
# else (a real directory, a symlink aimed somewhere else) is refused rather
# than absorbed, so a rerun can never merge into unmanaged contents.
# A false -L or -e is also what a failed lookup gives, so absence needs its own proof.
current_kind="$(python3 -I -c '
import os
import stat
import sys

try:
    found = os.lstat(os.path.join(sys.argv[1], sys.argv[2]))
    print("link" if stat.S_ISLNK(found.st_mode) else "other")
except FileNotFoundError:
    print("absent")
except OSError as error:
    sys.exit(str(error))
' "$DEST" "${CURRENT##*/}")" || {
  refuse "$CURRENT could not be checked." \
    "Check the permissions of the destination, or choose an empty destination."
}
if [[ "$current_kind" == link ]]; then
  current_target="$(readlink "$CURRENT")" || {
    refuse "$CURRENT could not be read." \
      "Check the link and its permissions, or choose an empty destination."
  }
  # One name beside the link: a path through a generation is not a generation.
  if [[ "${current_target%/}" != gen-* || "${current_target%/}" == */* ]]; then
    refuse "$CURRENT is a symlink to '$current_target', which this script does not manage." \
      "Move it aside, or choose an empty destination."
  fi
elif [[ "$current_kind" != absent ]]; then
  refuse "$CURRENT exists and is not a symlink managed by this script." \
    "Move it aside, or choose an empty destination."
fi

# No -p: a colliding generation directory is an error, not a merge.
collides=false
[[ ! -e "$GEN" && ! -L "$GEN" ]] || collides=true
mkdir "$GEN" || {
  # A mkdir that failed after it made the directory: nothing else removes it yet.
  "$collides" || rmdir "$GEN" 2>/dev/null || true
  refuse "no directory can be created in the destination: $DEST" \
    "Check its permissions and the free space, or choose a directory you can write to."
}
WORK=""
STAGE="$GEN"   # every artifact is generated straight into the new generation

# Does `current` serve generation $1? 0: yes. 1: proven not to. 2: cannot tell.
# A generation is deleted on the answer 1, so that one needs proof: the destination lists no
# `current`, or it resolves to a directory of another name. A false -ef, -L or -e is no proof,
# because a failed lookup reads the same. `ls` may color or quote a name, so Python lists them.
# A volume that ignores case serves `Current` as `current`, so that spelling is no absence either.
serves() {
  local target listed
  [[ -d "$1" ]] || return 2
  [[ "$CURRENT" -ef "$1" ]] && return 0
  listed="$(python3 -I -c '
import os
import sys

names = [name.casefold() for name in os.listdir(sys.argv[1])]
print("listed" if sys.argv[2].casefold() in names else "absent")
' "$DEST" "${CURRENT##*/}" 2>/dev/null)" || return 2
  [[ "$listed" != absent ]] || return 1
  [[ "$listed" == listed ]] || return 2
  target="$(cd -P "$CURRENT/" 2>/dev/null && pwd -P)" || return 2
  [[ -n "$target" && "${target##*/}" != "${1##*/}" ]] && return 1
  return 2
}

# shellcheck disable=SC2329  # invoked by the EXIT trap below
cleanup() {
  # A failure in here must not replace the status the run already has.
  # With the staging directory still here, the directory of the final name is another run's.
  [[ ! -e "$GEN" ]] || GEN_FINAL=""
  rm -rf "$WORK" "$GEN" || true
  # A generation renamed into place but never linked from `current` is an
  # orphan. Remove it so the destination only ever holds published sets.
  if [[ -n "$GEN_FINAL" ]]; then
    local state=0
    serves "$GEN_FINAL" || state=$?
    [[ "$state" -ne 1 ]] || rm -rf "$GEN_FINAL" || true
  fi
  remove_made
}
trap cleanup EXIT
# After the trap, so that no exit leaves it behind.
WORK="$(mktemp -d)" && [[ -n "$WORK" ]] || {
  refuse "no temporary directory can be created." \
    "Check the free space and the permissions at the path mktemp names above; TMPDIR moves it on Linux."
}

# --- certification font set --------------------------------------------------
# certify renders only with the font files its policy pins in
# document.fonts.manifest, so a policy with no manifest resolves every face to
# `missing`. With HWP_CERT_FONT_DIR set, its font files are copied into
# <generation>/fonts/ (certify resolves manifest paths relative to the policy
# and refuses ".." and hard links) and every policy pins them. Unset, the run
# still publishes, but says loudly that its policies certify without fonts.
FONT_MANIFEST_JSON='"none"'
if [[ -n "${HWP_CERT_FONT_DIR:-}" ]]; then
  FONT_MANIFEST_JSON="$(python3 - "$HWP_CERT_FONT_DIR" "$GEN/fonts" <<'PY'
import hashlib
import json
import os
import sys

source, target = sys.argv[1:3]


def cannot_copy(error):
    raise SystemExit("the fonts cannot be copied into the destination: %s. Check its free space and "
                     "permissions, or choose one with a shorter path." % error)


if not os.path.isdir(source):
    raise SystemExit("HWP_CERT_FONT_DIR is not a directory: " + source)
try:
    os.mkdir(target, 0o755)
except OSError as error:
    cannot_copy(error)
# The limits of certify (certification.rs MAX_FONT_FILES, MAX_FONT_FILE_BYTES,
# MAX_FONT_TOTAL_BYTES): a set past them would publish policies certify refuses.
MAX_FILES, MAX_FILE_BYTES, MAX_TOTAL_BYTES = 128, 32 * 1024 * 1024, 128 * 1024 * 1024
manifest, seen, total = [], set(), 0
for name in sorted(os.listdir(source)):
    path = os.path.join(source, name)
    if not name.lower().endswith((".ttf", ".otf", ".ttc")) or not os.path.isfile(path):
        continue
    with open(path, "rb") as handle:
        data = handle.read()
    total += len(data)
    if len(data) > MAX_FILE_BYTES:
        raise SystemExit("HWP_CERT_FONT_DIR font exceeds the 32 MiB per-file limit of certify: " + name)
    if total > MAX_TOTAL_BYTES:
        raise SystemExit("HWP_CERT_FONT_DIR fonts exceed the 128 MiB total limit of certify")
    if len(manifest) >= MAX_FILES:
        raise SystemExit("HWP_CERT_FONT_DIR holds more than the 128-font limit of certify")
    digest = hashlib.sha256(data).hexdigest()
    # certify refuses a manifest pinning the same bytes twice.
    if digest in seen:
        raise SystemExit("HWP_CERT_FONT_DIR holds the same font bytes twice: " + name)
    seen.add(digest)
    try:
        fd = os.open(os.path.join(target, name), os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
        with os.fdopen(fd, "wb") as handle:
            handle.write(data)
    except OSError as error:
        cannot_copy(error)
    manifest.append({"path": "fonts/" + name, "sha256": digest})
if not manifest:
    raise SystemExit("HWP_CERT_FONT_DIR holds no .ttf/.otf/.ttc file: " + source)
print(json.dumps(manifest, ensure_ascii=False))
PY
)" || refuse "HWP_CERT_FONT_DIR could not be pinned; nothing was generated."
else
  warn 'WARNING: HWP_CERT_FONT_DIR is not set. The generated policies pin no font' \
    'manifest, so ahwp certify resolves every face as missing and the fonts rule' \
    'fails. The index records "font_manifest": "none".'
fi

FAILED=0
declare -a ROWS=()
declare -a REPORT=()
declare -a KNOWN_FAILURES=()   # <case>\t<reason>\t<issue>, one per excluded case
declare -a OUTCOMES=()         # <case>\t<outcome>, exactly one per expected case
declare -a SKIPS=()            # <case>\t<reason code>\t<detail>, one per skip

# --- expected-case manifest --------------------------------------------------
# Every case this gate is responsible for. A case that ends the run without
# exactly one typed outcome (published, known_failure or skipped) is a hole in
# the evidence, so the run fails closed rather than publishing a set that only
# looks complete. Series E, F and G are deliberately absent: the checklist
# records that bisection as closed and its diagnostic outputs removed.
EXPECTED_CASES=(
  A1 A2 A3 A4 A5 A6
  B1 B2 B3 B4 B5
  C1 C2 C3 C4 C5 C6 C7 C8 C9
  D1 D2 D3
  H1 H2
  I1
  J1
  K1 K2 K3
  L1
  M N
  O_official_hwp O_official_hwpx
  O_report_hwp O_report_hwpx
  O_plan_hwp O_plan_hwpx
  O_notice_hwp O_notice_hwpx
  O_minutes_hwp O_minutes_hwpx
  O_press_hwp O_press_hwpx
  P1_merge P2_split P3_compare_readonly P4_distdoc_read
  P5_set_cell_blank_line P6_set_cell_para
  Q1_cover_hwp Q2_cover_hwpx Q3_chapter_tabs_hwp Q4_chapter_tabs_hwpx
)

# The only reasons a case may end as `skipped`. Anything else is a failure:
# an untyped skip is how a silent gap gets written into an index that then
# reads as complete coverage.
SKIP_REASONS=(private_input_missing series_not_regenerable)

# A published artifact name may carry a fragment suffix (ahwp split emits one
# file per section); the case that owns those artifacts is the unsuffixed id.
case_of() {
  local series="$1"
  [[ "$series" =~ ^(.*)_[0-9]{3}$ ]] && series="${BASH_REMATCH[1]}"
  printf '%s' "$series"
}

has_outcome() {
  [[ ${#OUTCOMES[@]} -eq 0 ]] && return 1
  printf '%s\n' "${OUTCOMES[@]}" | cut -f1 | grep -xF "$1" >/dev/null
}

outcome() {
  if has_outcome "$1"; then
    return 0   # a case with several artifacts reports its outcome once
  fi
  OUTCOMES+=("$1"$'\t'"$2")
}

# Self-reread and structure gate, identical to tools/gen_verification_set.sh.
reread_and_validate() {
  local artifact="$1"
  local reread_stderr validate_json
  if ! reread_stderr="$("$HWP" cat "$artifact" 2>&1 >/dev/null)"; then
    echo "self-reread failed: $(basename "$artifact")" >&2
    return 1
  fi
  if [[ -n "$reread_stderr" ]] && grep -qiE 'warning|warn|error|오류|경고|손상' <<<"$reread_stderr"; then
    echo "self-reread warning: $(basename "$artifact"): $reread_stderr" >&2
    return 1
  fi
  if ! validate_json="$("$HWP" validate --json "$artifact")"; then
    echo "structure validation failed: $(basename "$artifact")" >&2
    return 1
  fi
  python3 -c '
import json
import sys
result = json.load(sys.stdin)
if not result.get("valid") or result.get("warnings"):
    raise SystemExit(1)
' <<<"$validate_json" || return 1
}

# Render an argv as the reproducible command string stored in the index.
# Working, staging and destination prefixes are stripped and any surviving
# absolute path is redacted, so no private path ever reaches the index.
index_command() {
  local out='' arg
  for arg in "$@"; do
    arg="${arg//"$HWP"/ahwp}"
    arg="${arg//"$WORK"\//}"
    arg="${arg//"$STAGE"\//}"
    arg="${arg//"$DEST"\//}"
    arg="${arg//"$REPO"\//}"
    [[ "$arg" == /* ]] && arg='<redacted-path>'
    case "$arg" in
      *[![:alnum:]/._=:@-]*) arg="'${arg//\'/\'\\\'\'}'" ;;
    esac
    out+="${out:+ }$arg"
  done
  printf '%s' "$out"
}

# A failure of a case listed in HWP_REGRESSION_ALLOW_KNOWN_FAILURES is recorded
# against its tracking issue and the run continues. It is still not published
# and still not a pass; any other failure fails the whole run closed.
# fail <case> <stage> <detail>. An excluded case is excused only for the exact
# failure its table row describes; anything else about that case still fails the
# run closed.
fail() {
  local case_id="$1" stage="$2" detail="$3"
  local expected_stage fingerprint issue
  if is_excluded "$case_id"; then
    IFS='|' read -r expected_stage fingerprint issue <<<"$(known_failure_spec "$case_id")"
    if [[ "$stage" != "$expected_stage" ]]; then
      FAILED=1
      REPORT+=("FAIL  $case_id  excluded at stage '$expected_stage' but failed at '$stage': $detail")
      outcome "$case_id" failed
      return 0
    fi
    if [[ "$detail" != *"$fingerprint"* ]]; then
      FAILED=1
      REPORT+=("FAIL  $case_id  excluded for '$fingerprint' but failed differently: $detail")
      outcome "$case_id" failed
      return 0
    fi
    KNOWN_FAILURES+=("$case_id"$'\t'"$stage"$'\t'"$fingerprint"$'\t'"$detail"$'\t'"$issue")
    REPORT+=("known  $case_id  [$stage] $detail")
    outcome "$case_id" known_failure
    return 0
  fi
  FAILED=1
  REPORT+=("FAIL  $case_id  [$stage] $detail")
  outcome "$case_id" failed
}

# skip <case> <reason code> <detail>. The reason code is closed vocabulary: an
# unrecognized one is itself a failure, so a new kind of hole cannot enter the
# index disguised as an ordinary skip.
skip() {
  local case_id="$1" reason="$2" detail="$3" allowed
  for allowed in "${SKIP_REASONS[@]}"; do
    if [[ "$reason" == "$allowed" ]]; then
      SKIPS+=("$case_id"$'\t'"$reason"$'\t'"$detail")
      REPORT+=("skip  $case_id  [$reason] $detail")
      outcome "$case_id" skipped
      return 0
    fi
  done
  fail "$case_id" coverage "unrecognized skip reason '$reason': $detail"
}

# push_row <series> <staged artifact> <command> <sha256> <reread> <validate>
# A row is one tab-separated line, so a command carrying a newline or a tab (a
# --set-cell value with a blank-line paragraph break does) is escaped rather
# than allowed to split the row.
push_row() {
  local cmd="$3"
  cmd="${cmd//$'\n'/\\n}"
  cmd="${cmd//$'\t'/\\t}"
  ROWS+=("$1"$'\t'"$(basename "$2")"$'\t'"$2"$'\t'"$4"$'\t'"$5"$'\t'"$6"$'\t'"$cmd")
  REPORT+=("pass  $1  $(basename "$2")")
  outcome "$(case_of "$1")" published
}

# record <series> <staged artifact> <command string>
record() {
  local series="$1" src="$2" cmd="$3"
  local name hash
  name="$(basename "$src")"
  if [[ ! -s "$src" ]]; then
    fail "$series" generation "missing or empty output: $name"
    return 0
  fi
  if ! reread_and_validate "$src"; then
    fail "$series" gate "reread/validate gate failed: $name"
    return 0
  fi
  hash="$(shasum -a 256 "$src" | awk '{print $1}')"
  if [[ -z "$hash" ]]; then
    fail "$series" gate "empty hash: $name"
    return 0
  fi
  push_row "$series" "$src" "$cmd" "$hash" pass pass
  return 0
}

# emit <series> <staged artifact> <argv...> - generate then record.
emit() {
  local series="$1" out="$2"
  shift 2
  local cmd
  cmd="$(index_command "$@")"
  if ! "$@" >/dev/null 2>&1; then
    fail "$series" generation "generation failed: $(basename "$out")"
    return 0
  fi
  record "$series" "$out" "$cmd"
}

progress "Destination: $DEST"
progress "Binary: $HWP_PATH ($HWP_VERSION, sha256 ${HWP_SHA256:0:12}..., explicit=$HWP_EXPLICIT)"

# --- delegated generation ----------------------------------------------------
# Series A, B, C, D, H, I, J, K and L come from the rounds 13-23 generator, which
# in turn runs tools/gen_effects_cases.py for the IR-surgery cases. Series O comes
# from the same generator's default phase-02.2 mode. Nothing is reimplemented
# here; this script absorbs their outputs into one gated, indexed set.
GENERATOR="${HWP_REGRESSION_GENERATOR:-$REPO/tools/gen_verification_set.sh}"
LEGACY_DIR="$WORK/legacy"
LEGACY_LOG="$WORK/legacy.log"
LEGACY_CMD="tools/gen_verification_set.sh --legacy <destination>"
mkdir -p "$LEGACY_DIR"
progress "Delegating series A-L to tools/gen_verification_set.sh --legacy"
LEGACY_STATUS=0
HWP_BIN="$HWP" bash "$GENERATOR" --legacy "$LEGACY_DIR" \
  >"$LEGACY_LOG" 2>&1 || LEGACY_STATUS=$?

# absorb <case> <file name> [<fallback log key>] - map one delegated report line
# onto this script's outcome table. The delegated generator marks each case
# pass, skip or fail. A case the generator said nothing about is not a skip: an
# early exit looks exactly like that from here, so it fails closed.
absorb() {
  local case_id="$1" name="$2" fallback="${3:-}" line detail
  line="$(grep -m1 -F -- "$name" "$LEGACY_LOG" || true)"
  if [[ -z "$line" && -n "$fallback" ]]; then
    line="$(grep -m1 -F -- "$fallback" "$LEGACY_LOG" || true)"
  fi
  if [[ -z "$line" ]]; then
    fail "$case_id" delegation "delegated generator reported no outcome for $name (exit $LEGACY_STATUS)"
    return 0
  fi
  detail="${line#* }"
  detail="${detail# }"
  case "$line" in
    '✅'*)
      mv -f "$LEGACY_DIR/$name" "$STAGE/$name"
      record "$case_id" "$STAGE/$name" "$LEGACY_CMD (case $name)"
      ;;
    '⏭'*) skip "$case_id" private_input_missing "$detail" ;;
    *)    fail "$case_id" fidelity "delegated case failed: $detail" ;;
  esac
  return 0
}

# --- A. The full pipeline on real documents ---------------------------------
# A5 and A6 need the private approval document from the ground-truth corpus.
absorb A1 'A1A2_work_report_변환.hwpx' 'A1A2_work_report'
absorb A2 'A1A2_work_report_왕복.hwp' 'A1A2_work_report'
absorb A3 'A3A4_annual_report_변환.hwpx' 'A3A4_annual_report'
absorb A4 'A3A4_annual_report_왕복.hwp' 'A3A4_annual_report'
absorb A5 'A5A6_품의_변환.hwpx' 'A5A6_품의'
absorb A6 'A5A6_품의_왕복.hwp' 'A5A6_품의'

# --- B. Minimal per-feature files -------------------------------------------
absorb B1 'B1_책갈피.hwp'
absorb B2 'B2_책갈피.hwpx'
absorb B3 'B3_하이퍼링크.hwp'
absorb B4 'B4_하이퍼링크.hwpx'
absorb B5 'B5_복합.hwp'

# --- C. Character effects and summary information ---------------------------
absorb C1 'C1_그림자.hwpx'
absorb C2 'C2_외곽선.hwpx'
absorb C3 'C3_양각음각.hwpx'
absorb C4 'C4_첨자.hwpx'
absorb C5 'C5_밑줄모양.hwpx'
absorb C6 'C6_번호형식.hwpx'
absorb C7 'C7_글자효과통합.hwpx'
absorb C8 'C8_요약정보.hwp'
absorb C9 'C9_요약정보.hwpx'

# --- D. Seal stamping and user tabs -----------------------------------------
absorb D1 'D1_도장.hwpx'
absorb D2 'D2_도장.hwp'
absorb D3 'D3_사용자탭.hwpx'

# Series E, F and G are not regenerated. The checklist records that bisection as
# closed on 2026-07-18 (the raw 0x09 body tab, fixed) and its diagnostic outputs
# were removed from the folder to prevent false readings.

# --- H and I. The markdown import round-trip --------------------------------
absorb H1 'H1_md왕복.hwpx'
absorb H2 'H2_md왕복.hwp'
absorb I1 'I1_md이미지코드.hwpx'

# --- J. Page border cross-conversion ----------------------------------------
# The source is a private bordered document from the ground-truth corpus.
absorb J1 'J1_쪽테두리.hwpx'

# --- K. Cell merging and column manipulation --------------------------------
absorb K1 'K1_셀병합.hwpx'
absorb K2 'K2_셀병합.hwp'
absorb K3 'K3_열조작.hwpx'

# --- L. Equation emission ----------------------------------------------------
absorb L1 'L1_수식.hwpx'

# --- M and N. Private source-preserving and package-surgical edits ----------
# Both series need a private, genuinely complex source document that is not
# committed, and the series N harness (run-authoring-validation-c.sh) is private
# and absent from this repository. Their case matrices also address anchors that
# only exist inside that specific document, so they cannot be generated from a
# path alone. They stay a manual step; the variables below only record whether
# the owner has a source on hand.
if [[ -n "${HWP_SERIES_M_SOURCE:-}" && -f "${HWP_SERIES_M_SOURCE:-}" ]]; then
  skip M series_not_regenerable "source supplied via HWP_SERIES_M_SOURCE; the case matrix is document-specific and stays manual"
else
  skip M series_not_regenerable "no source: set HWP_SERIES_M_SOURCE to a private complex HWP"
fi
if [[ -n "${HWP_SERIES_N_SOURCE:-}" && -f "${HWP_SERIES_N_SOURCE:-}" ]]; then
  skip N series_not_regenerable "source supplied via HWP_SERIES_N_SOURCE; run-authoring-validation-c.sh is private and not reconstructed here"
else
  skip N series_not_regenerable "no source: set HWP_SERIES_N_SOURCE to a private complex HWPX"
fi

# --- O. Phase 2.2 official profiles -----------------------------------------
# The delegated generator already gates and hashes each of its twelve artifacts
# and writes those columns into phase-02.2-index.tsv; reuse them rather than
# re-reading and re-hashing the same bytes.
O_DIR="$WORK/phase-02.2"
O_CMD="tools/gen_verification_set.sh <destination>"
mkdir -p "$O_DIR"
progress "Delegating series O to tools/gen_verification_set.sh (phase-02.2 mode)"
if HWP_BIN="$HWP" bash "$GENERATOR" "$O_DIR" >"$WORK/phase-02.2.log" 2>&1; then
  while IFS=$'\t' read -r profile format digest _rest; do
    [[ "$profile" == 'profile' || -z "$profile" ]] && continue
    o_name="phase-02.2-${profile}.${format}"
    if [[ -s "$O_DIR/$o_name" ]]; then
      mv -f "$O_DIR/$o_name" "$STAGE/$o_name"
      push_row "O_${profile}_${format}" "$STAGE/$o_name" "$O_CMD (profile $profile, $format)" \
        "$digest" pass pass
    else
      fail "O_${profile}_${format}" generation "delegated generator published no $o_name"
    fi
  done < "$O_DIR/phase-02.2-index.tsv"
else
  # Fail every case the delegation owns. A single "O" line would leave twelve
  # expected cases with no outcome, which is exactly the hole this table closes.
  for o_profile in official report plan notice minutes press; do
    for o_format in hwp hwpx; do
      fail "O_${o_profile}_${o_format}" delegation "delegated phase-02.2 generation failed; see the generator output"
    done
  done
fi

# --- P. Document-level workflows and Phase 3.1 cell paragraphs (D-01) -------
# These have no checklist series of their own yet; they carry a P prefix so they
# sort after O in the index.
SAMPLE="$REPO/fixtures/samples/report-tables.hwpx"
if [[ -f "$SAMPLE" ]]; then
  cp "$SAMPLE" "$WORK/merge_a.hwpx"
  cat > "$WORK/merge_b.md" <<'MD'
# 병합 검증 문서

첫째 문단입니다. 병합된 두 번째 구역의 본문이 살아 있는지 확인합니다.

둘째 문단입니다. 구역 경계 뒤의 문단 흐름을 확인합니다.
MD
  "$HWP" new --from "$WORK/merge_b.md" -o "$WORK/merge_b.hwpx" >/dev/null 2>&1 || true
fi

if [[ -s "${WORK}/merge_a.hwpx" && -s "${WORK}/merge_b.hwpx" ]]; then
  emit P1_merge "$STAGE/P1_merge.hwpx" \
    "$HWP" merge "$WORK/merge_a.hwpx" "$WORK/merge_b.hwpx" \
    -o "$STAGE/P1_merge.hwpx" --loss-report "$WORK/merge-loss.json"
else
  fail P1_merge generation "no merge inputs: the committed fixture fixtures/samples/report-tables.hwpx is missing"
fi

# Split the merged document: one section per merge input, so the fragments are
# the round trip of the merge case.
if [[ -s "$STAGE/P1_merge.hwpx" ]]; then
  mkdir -p "$WORK/split"
  if "$HWP" split "$STAGE/P1_merge.hwpx" --out-dir "$WORK/split" \
      --loss-report "$WORK/split-loss.json" >/dev/null 2>&1; then
    fragment_index=0
    for fragment in "$WORK"/split/*.hwpx; do
      [[ -e "$fragment" ]] || continue
      fragment_index=$((fragment_index + 1))
      fragment_name="$(basename "$fragment")"
      mv -f "$fragment" "$STAGE/$fragment_name"
      record "$(printf 'P2_split_%03d' "$fragment_index")" "$STAGE/$fragment_name" \
        "ahwp split P1_merge.hwpx --out-dir <directory> --loss-report <file>"
    done
    [[ "$fragment_index" -gt 0 ]] || fail P2_split generation "split produced no fragment"
  else
    fail P2_split generation "split failed on P1_merge.hwpx"
  fi
else
  fail P2_split generation "no merged document to split: P1_merge did not publish"
fi

# ahwp compare is read-only: it never opens in Hancom, so this row carries the
# comparison report's own hash and no receipt policy. Run it from the working
# directory with relative arguments so no absolute path lands in the report.
if [[ -s "$STAGE/P1_merge-001.hwpx" ]]; then
  cp "$STAGE/P1_merge-001.hwpx" "$WORK/P1_merge-001.hwpx"
  compare_status=0
  (cd "$WORK" && "$HWP" compare P1_merge-001.hwpx merge_a.hwpx --format json) \
    > "$STAGE/P3_compare.json" 2>/dev/null || compare_status=$?
  # diff(1) exit codes: 0 identical, 1 differences found, 2 the run itself failed.
  if [[ "$compare_status" -le 1 && -s "$STAGE/P3_compare.json" ]]; then
    compare_hash="$(shasum -a 256 "$STAGE/P3_compare.json" | awk '{print $1}')"
    push_row P3_compare_readonly "$STAGE/P3_compare.json" \
      "ahwp compare P1_merge-001.hwpx merge_a.hwpx --format json" \
      "$compare_hash" 'n/a (read-only)' 'n/a (read-only)'
  else
    fail P3_compare_readonly generation "compare run failed (exit $compare_status)"
  fi
else
  fail P3_compare_readonly generation "no split fragment to compare: P2_split did not publish"
fi

# GA-2 distribution-document read. The source is a genuine corpus document; it is
# never copied into the destination and its path never reaches the index.
if [[ -n "${HWP_CORPUS_DIR:-}" && -d "${HWP_CORPUS_DIR:-}" ]]; then
  # find fails on an unreadable directory; under set -e and pipefail that would abort the run
  # instead of choosing no document. sed reads all of its input, so sort never loses its reader.
  distdoc="$(find "$HWP_CORPUS_DIR" -type f -name 'dist-*.hwp' 2>/dev/null | sort | sed -n 1p || true)"
  if [[ -n "$distdoc" ]]; then
    emit P4_distdoc_read "$STAGE/P4_distdoc.hwpx" \
      "$HWP" convert "$distdoc" -o "$STAGE/P4_distdoc.hwpx"
  else
    skip P4_distdoc_read private_input_missing "no dist-*.hwp under HWP_CORPUS_DIR"
  fi
else
  skip P4_distdoc_read private_input_missing "no corpus: set HWP_CORPUS_DIR to the ground-truth corpus directory"
fi

# Phase 3.1 multi-paragraph cells: a blank line in a --set-cell value becomes two
# paragraphs in the cell, and --set-cell-para shapes every paragraph of that cell.
if [[ -f "$SAMPLE" ]]; then
  cell_value="$(printf '첫째 문단입니다.\n\n둘째 문단입니다.')"
  emit P5_set_cell_blank_line "$STAGE/P5_셀문단.hwpx" \
    "$HWP" edit "$SAMPLE" -o "$STAGE/P5_셀문단.hwpx" --set-cell "0:1:1=$cell_value"
  emit P6_set_cell_para "$STAGE/P6_셀문단모양.hwpx" \
    "$HWP" edit "$SAMPLE" -o "$STAGE/P6_셀문단모양.hwpx" \
    --set-cell "0:1:1=$cell_value" \
    --set-cell-para "0:1:1=>line-spacing:180,align:center"
else
  fail P5_set_cell_blank_line generation "the committed fixture fixtures/samples/report-tables.hwpx is missing"
  fail P6_set_cell_para generation "the committed fixture fixtures/samples/report-tables.hwpx is missing"
fi

# --- Q. Floating pictures from DocumentSpec 2.1 -----------------------------
COVER_SPEC="$REPO/examples/document-spec-v2/cover.json"
emit Q1_cover_hwp "$STAGE/Q1_cover.hwp" \
  "$HWP" compose "$COVER_SPEC" -o "$STAGE/Q1_cover.hwp"
emit Q2_cover_hwpx "$STAGE/Q2_cover.hwpx" \
  "$HWP" compose "$COVER_SPEC" -o "$STAGE/Q2_cover.hwpx"
TABS_SPEC="$REPO/examples/document-spec-v2/chapter-tabs.json"
emit Q3_chapter_tabs_hwp "$STAGE/Q3_chapter_tabs.hwp" \
  "$HWP" compose "$TABS_SPEC" -o "$STAGE/Q3_chapter_tabs.hwp"
emit Q4_chapter_tabs_hwpx "$STAGE/Q4_chapter_tabs.hwpx" \
  "$HWP" compose "$TABS_SPEC" -o "$STAGE/Q4_chapter_tabs.hwpx"

# --- reconcile the delegated exit status ------------------------------------
# The legacy generator exits non-zero when one of its cases failed, and every
# such case has already become a `failed` or `known_failure` outcome above. A
# non-zero exit with no failing case is something else entirely - a crash, a
# missing interpreter, a destination refusal - and it must not be swallowed.
if [[ "$LEGACY_STATUS" -ne 0 ]]; then
  legacy_failures=0
  for delegated_case in A1 A2 A3 A4 A5 A6 B1 B2 B3 B4 B5 \
    C1 C2 C3 C4 C5 C6 C7 C8 C9 D1 D2 D3 H1 H2 I1 J1 K1 K2 K3 L1; do
    if [[ ${#OUTCOMES[@]} -gt 0 ]] && printf '%s\n' "${OUTCOMES[@]}" \
      | grep -E "^${delegated_case}"$'\t'"(failed|known_failure)$" >/dev/null; then
      legacy_failures=$((legacy_failures + 1))
    fi
  done
  if [[ "$legacy_failures" -eq 0 ]]; then
    FAILED=1
    REPORT+=("FAIL  delegation  tools/gen_verification_set.sh --legacy exited $LEGACY_STATUS with no failing case to explain it")
  fi
fi

# --- coverage ----------------------------------------------------------------
# Exactly one typed outcome per expected case. Zero outcomes means the run lost
# a case somewhere; more than one means two code paths claimed it. Either way
# the set is not the evidence the index would say it is.
for expected_case in "${EXPECTED_CASES[@]}"; do
  outcome_count=0
  if [[ ${#OUTCOMES[@]} -gt 0 ]]; then
    outcome_count="$(printf '%s\n' "${OUTCOMES[@]}" | cut -f1 | grep -cxF "$expected_case" || true)"
  fi
  if [[ "$outcome_count" -ne 1 ]]; then
    FAILED=1
    REPORT+=("FAIL  $expected_case  expected exactly one outcome, got $outcome_count")
  fi
done
for recorded_case in ${OUTCOMES[@]+"${OUTCOMES[@]}"}; do
  recorded_case="${recorded_case%%$'\t'*}"
  if ! printf '%s\n' "${EXPECTED_CASES[@]}" | grep -xF "$recorded_case" >/dev/null; then
    FAILED=1
    REPORT+=("FAIL  $recorded_case  reported an outcome but is not in the expected-case manifest")
  fi
done

# A listed case that did not fail is a stale entry: say so, so the list does not
# outlive the defect it excuses.
for excluded_id in ${EXCLUDE[@]+"${EXCLUDE[@]}"}; do
  excluded_seen=0
  for recorded in ${KNOWN_FAILURES[@]+"${KNOWN_FAILURES[@]}"}; do
    [[ "${recorded%%$'\t'*}" == "$excluded_id" ]] && excluded_seen=1
  done
  [[ "$excluded_seen" -eq 1 ]] && continue
  if [[ ${#ROWS[@]} -gt 0 ]] && printf '%s\n' "${ROWS[@]}" | cut -f1 | grep -xF "$excluded_id" >/dev/null; then
    REPORT+=("listed but passed  $excluded_id  remove it from $KNOWN_FAILURE_VAR")
  else
    REPORT+=("listed but not run  $excluded_id  the case never reported a result")
  fi
done

# Report how many cases the hatch excused, in both outcomes, so a run that is
# not a clean pass can never read as one.
outcome_summary() {
  local published_cases=0
  if [[ ${#OUTCOMES[@]} -gt 0 ]]; then
    published_cases="$(printf '%s\n' "${OUTCOMES[@]}" | grep -c $'\tpublished$' || true)"
  fi
  echo "Cases: ${#EXPECTED_CASES[@]} expected, $published_cases published, ${#KNOWN_FAILURES[@]} known failure(s), ${#SKIPS[@]} skipped"
  if [[ ${#KNOWN_FAILURES[@]} -gt 0 ]]; then
    echo "  known failures: $(printf '%s\n' "${KNOWN_FAILURES[@]}" | cut -f1 | paste -sd, -) (excluded by $KNOWN_FAILURE_VAR)"
  fi
  if [[ ${#SKIPS[@]} -gt 0 ]]; then
    echo "  skipped: $(printf '%s\n' "${SKIPS[@]}" | cut -f1 | paste -sd, -)"
  fi
  if [[ ${#KNOWN_FAILURES[@]} -gt 0 || ${#SKIPS[@]} -gt 0 ]]; then
    echo '  A run with known failures or skips is not a clean pass.'
  fi
}

# --- publish and index ------------------------------------------------------
if [[ "$FAILED" -ne 0 ]]; then
  echo
  echo "=== regeneration report ==="
  [[ ${#REPORT[@]} -eq 0 ]] || printf '%s\n' "${REPORT[@]}"
  echo
  echo "Regeneration failed; nothing was published and no index was written."
  outcome_summary
  echo 'No Hancom observation and no pass receipt was created by this run.'
  exit 1
fi

# Every artifact was generated straight into the new generation, so there is no
# per-file publish step: the bundle is completed in place and then published as
# one unit. What remains is the certify wiring (one policy per artifact naming
# the one receipt that will bind to it, plus an empty receipts directory) and
# the index, written through a temp file and renamed last inside the generation.
published=${#ROWS[@]}
KNOWN_FILE="$WORK/known-failures.tsv"
: >"$KNOWN_FILE"
[[ ${#KNOWN_FAILURES[@]} -eq 0 ]] || printf '%s\n' "${KNOWN_FAILURES[@]}" >"$KNOWN_FILE"
SKIP_FILE="$WORK/skips.tsv"
: >"$SKIP_FILE"
[[ ${#SKIPS[@]} -eq 0 ]] || printf '%s\n' "${SKIPS[@]}" >"$SKIP_FILE"
{
  [[ ${#ROWS[@]} -eq 0 ]] || printf '%s\n' "${ROWS[@]}"
} | python3 -c '
import json
import os
import stat
import sys
from datetime import datetime, timezone

schema, binary_json, gen, index_name, known_path, skip_path, excluded_by, fonts_json = sys.argv[1:9]
binary = json.loads(binary_json)
# A list of {path, sha256} pins under fonts/, or "none" without HWP_CERT_FONT_DIR.
font_manifest = json.loads(fonts_json)


# Create and write a file that must not already exist and must not be a
# symlink. O_EXCL plus O_NOFOLLOW means a planted symlink is an error, never a
# write through to whatever it points at.
def write_new(path, text):
    fd = os.open(path, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, 0o644)
    with os.fdopen(fd, "w", encoding="utf-8") as handle:
        handle.write(text)
        handle.flush()
        os.fsync(handle.fileno())


# A fresh, empty, non-symlink receipts directory the owner will fill in later.
# mkdir without exist_ok is the check: this directory is created by this run or
# the run fails, so a pre-existing receipts path can never be reused.
receipts = os.path.join(gen, "receipts")
os.mkdir(receipts, 0o755)

artifacts = []
for line in sys.stdin:
    line = line.rstrip("\n")
    if not line:
        continue
    series, name, _src, digest, reread, validate, command = line.split("\t")
    row = {
        "file": name,
        "series": series,
        "command": command,
        "sha256": digest,
        "internal_reread": reread,
        "internal_validate": validate,
        "policy": None,
    }
    # A read-only report never opens in Hancom, so it gets no receipt policy.
    if not reread.startswith("n/a"):
        receipt_rel = os.path.join("receipts", name + ".receipt.json")
        policy_name = name + ".policy.json"
        row["policy"] = policy_name
        row["receipt"] = receipt_rel
        # The policy sits beside its artifact rather than in a subdirectory:
        # certify resolves receipt relative to the policy file and refuses any
        # path holding a ".." component.
        policy = {
            "schema_version": "1.0",
            "document": {
                # The receipt attests a Hancom open. Font substitution on the
                # verifier host must not decide that question. The manifest
                # is the only font set certify renders with.
                "fonts": (
                    {"manifest": font_manifest, "forbid_substitution": False}
                    if font_manifest != "none"
                    else {"forbid_substitution": False}
                ),
                # require_artifact_sha256 binds this receipt to this artifact:
                # a receipt with no hash, or one carrying another artifacts
                # hash, is refused instead of standing in for it.
                "hancom_open": {
                    "receipt": receipt_rel,
                    "require_pass": True,
                    "require_artifact_sha256": True,
                },
            },
            "render": {},
        }
        write_new(
            os.path.join(gen, policy_name),
            json.dumps(policy, ensure_ascii=False, indent=2) + "\n",
        )
    artifacts.append(row)

# Cases excluded by the known-failure hatch. They have no artifact row: they
# failed, were not published, and are not a pass. The entry names the issue that
# tracks the defect and the variable that let the run continue.
known_failures = []
with open(known_path, encoding="utf-8") as handle:
    for line in handle:
        line = line.rstrip("\n")
        if not line:
            continue
        case, stage, fingerprint, reason, issue = line.split("\t")
        known_failures.append(
            {
                "case": case,
                "stage": stage,
                "fingerprint": fingerprint,
                "reason": reason,
                "issue": issue,
                "excluded_by": excluded_by,
            }
        )

# Cases that produced no artifact because an input this repository does not
# carry was absent. Recording them is what lets the index prove complete
# coverage: published + known_failures + skips accounts for every expected case.
skips = []
with open(skip_path, encoding="utf-8") as handle:
    for line in handle:
        line = line.rstrip("\n")
        if not line:
            continue
        case, reason, detail = line.split("\t")
        skips.append({"case": case, "reason": reason, "detail": detail})

index = {
    "schema": schema,
    "generated_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
    # Which build this set is evidence for. Without the hash an index cannot
    # distinguish two runs of the same version number.
    "binary": binary,
    # A clean pass is every expected case published. Anything excused or
    # skipped leaves a hole in the evidence, and a consumer that only checks
    # whether an index file exists must still be able to see that hole.
    "clean": not known_failures and not skips,
    "artifacts": artifacts,
    "known_failures": known_failures,
    "skips": skips,
    # Which fonts the policies pin for certify, or "none": a fontless set must
    # not read as one certified against real fonts.
    "font_manifest": font_manifest,
}
# Every child of the generation must be a regular file or the receipts
# directory. A symlink here would publish a pointer to something outside the
# evidence set under a name the index vouches for.
for entry in sorted(os.listdir(gen)):
    child = os.path.join(gen, entry)
    info = os.lstat(child)
    if stat.S_ISLNK(info.st_mode):
        raise SystemExit("refusing to publish a symlink: " + entry)
    if entry == "receipts":
        if not stat.S_ISDIR(info.st_mode) or os.listdir(child):
            raise SystemExit("receipts must be a fresh empty directory")
        continue
    if entry == "fonts" and font_manifest != "none":
        pinned = sorted(pin["path"][len("fonts/"):] for pin in font_manifest)
        if not stat.S_ISDIR(info.st_mode) or sorted(os.listdir(child)) != pinned or not all(
            stat.S_ISREG(os.lstat(os.path.join(child, name)).st_mode) for name in pinned
        ):
            raise SystemExit("fonts must hold exactly the pinned regular files")
        continue
    if not stat.S_ISREG(info.st_mode):
        raise SystemExit("refusing to publish a non-regular file: " + entry)

# The index is the completion receipt, so it lands last and atomically: a
# reader either sees no index or sees a complete one.
index_tmp = os.path.join(gen, "." + index_name + ".tmp")
write_new(index_tmp, json.dumps(index, ensure_ascii=False, indent=2) + "\n")
os.rename(index_tmp, os.path.join(gen, index_name))

# Flush the whole generation before the caller renames it into place, so a
# crash between publish and the next boot cannot leave named-but-empty files.
for entry in sorted(os.listdir(gen)) + [
    pin["path"] for pin in (font_manifest if font_manifest != "none" else [])
]:
    child = os.path.join(gen, entry)
    if os.path.isfile(child):
        fd = os.open(child, os.O_RDONLY | os.O_NOFOLLOW)
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
# fonts/ first: its own entries persist only through an fsync of that directory.
for directory in ([os.path.join(gen, "fonts")] if font_manifest != "none" else []) + [gen]:
    dir_fd = os.open(directory, os.O_RDONLY)
    try:
        os.fsync(dir_fd)
    finally:
        os.close(dir_fd)
' "$INDEX_SCHEMA" "$BINARY_JSON" "$GEN" "$INDEX_NAME" "$KNOWN_FILE" "$SKIP_FILE" "$KNOWN_FAILURE_VAR" \
  "$FONT_MANIFEST_JSON" || {
  echo 'bundle assembly failed; the previous generation is untouched.' >&2
  exit 1
}

# --- publish -----------------------------------------------------------------
# Two renames, both atomic, in this order: the finished generation becomes an
# immutable gen-<timestamp> directory, then `current` swings onto it. Until the
# second rename lands, every reader still sees the previous generation whole.
GEN_NAME="gen-$GEN_STAMP"
if [[ -e "$DEST/$GEN_NAME" || -L "$DEST/$GEN_NAME" ]]; then
  echo "generation already exists: $DEST/$GEN_NAME; nothing was published. Run again." >&2
  exit 1
fi

# Only what this script itself published: a real directory with a name it makes. A symlink
# beside it can serve the same directory, and would follow `current` after the swap. `find -P`
# does not follow the link, `command` passes over a shell function that could. Status 2: the
# lookup failed, so nobody knows.
is_generation() {
  local found
  [[ "${1##*/}" =~ ^gen-[0-9]{8}T[0-9]{6}Z$ ]] || return 1
  found="$(command find -P "$1" -prune -type d 2>/dev/null)" || return 2
  [[ -n "$found" ]]
}

# Pruning keeps the generation `current` serves now, so find it before the swap.
PREVIOUS=""
for candidate in "$DEST"/gen-*; do
  if is_generation "$candidate" && [[ "$CURRENT" -ef "$candidate" ]]; then
    PREVIOUS="$candidate"
  fi
done

# From here on the exit status says what `current` serves, so every exit names its status:
# a failing command must not end the run.
set +e
# A signal between the two renames would run cleanup while the helper is still at work.
trap '' INT TERM HUP
GEN_FINAL="$DEST/$GEN_NAME"
swap_status=0
# The new link starts inside the generation, so it goes away with it if the swap fails.
# Not `mv` for the swap: it follows `current` and drops the link inside the old generation.
python3 -I -c '
import os
import sys

staged, final, current = sys.argv[1:4]
os.symlink(os.path.basename(final), os.path.join(staged, ".current"))
os.rename(staged, final)
os.replace(os.path.join(final, ".current"), current)
' "$GEN" "$GEN_FINAL" "$CURRENT" || swap_status=$?
trap - INT TERM HUP

# The helper can fail after the swap took effect, so ask `current`, not its status.
served=0
serves "$GEN_FINAL" || served=$?
if [[ "$served" -eq 1 ]] || [[ ! -e "$GEN_FINAL" && -d "$GEN" ]]; then
  if [[ "$served" -eq 1 ]]; then
    # Remove it on this proof: a second look in cleanup could fail and leave it behind.
    # While the staging directory is here the rename did not happen: the other one is not ours.
    [[ -e "$GEN" ]] || rm -rf "$GEN_FINAL" \
      || warn "warning: the unpublished $GEN_FINAL could not be removed; remove it by hand."
    GEN_FINAL=""
  fi
  echo "$CURRENT could not be switched; nothing was published." >&2
  echo "Check the free space and the permissions of $DEST, then run again." >&2
  exit 1
fi
if [[ "$served" -ne 0 || ! -f "$CURRENT/$INDEX_NAME" ]]; then
  GEN_FINAL=""   # keep it: cleanup may read `current` again and decide otherwise
  echo "cannot confirm which generation $CURRENT serves; the new one is $DEST/$GEN_NAME." >&2
  echo 'No generation was removed. Check the link by hand before using the set.' >&2
  exit 4
fi
GEN_FINAL=""   # published: no longer an orphan, whatever a later look at `current` says
[[ "$swap_status" -eq 0 ]] \
  || warn "warning: the switch reported status $swap_status, but $CURRENT serves the new generation."

# Keep the generation `current` points at plus the one before it: the owner may
# have written receipts into the previous generation, and losing those to a
# rerun would destroy real observations. Anything older is removed, so the
# destination never accumulates orphan artifacts.
# Without a generation before it, any of the others may be the one with the receipts.
unpruned=0
unknown=0
prunable=()
for stale in "$DEST"/gen-*; do
  kind=0
  is_generation "$stale" || kind=$?
  [[ "$kind" -ne 2 ]] || unknown=$((unknown + 1))
  [[ "$kind" -eq 0 ]] || continue
  [[ "$stale" != "$DEST/$GEN_NAME" ]] || continue
  if [[ -z "$PREVIOUS" ]]; then
    unpruned=$((unpruned + 1))
    continue
  fi
  # An unreadable previous generation must not make its own entry look stale.
  [[ -d "$PREVIOUS" && "$stale" != "$PREVIOUS" && ! "$stale" -ef "$PREVIOUS" ]] || continue
  state=0
  serves "$stale" || state=$?
  if [[ "$state" -ne 1 ]]; then
    echo "cannot confirm that $CURRENT does not serve $stale; the new one is $DEST/$GEN_NAME." >&2
    echo 'No generation was removed. Check the link by hand before using the set.' >&2
    exit 4
  fi
  prunable+=("$stale")
done
# Only now, when every answer is known. The bash 3.2 of macOS takes an empty array for unset.
for stale in ${prunable[@]+"${prunable[@]}"}; do
  rm -rf "$stale" \
    || warn "warning: the old generation $stale could not be removed; remove it by hand."
done
if [[ "$unknown" -gt 0 ]]; then
  warn "warning: the type of $unknown gen-* entries in $DEST could not be checked; they were kept." \
    "Check the permissions of $DEST. Look for receipts in the entries before removing any by hand."
fi
if [[ "$unpruned" -gt 0 ]]; then
  warn "warning: $CURRENT served no generation this run could find, so no old generation was removed." \
    "Remove the ones you do not need by hand; look for receipts in them first."
fi

echo
echo "=== regeneration report ==="
[[ ${#REPORT[@]} -eq 0 ]] || printf '%s\n' "${REPORT[@]}"
echo
echo "Published: $published artifact(s) in generation $GEN_NAME"
echo "Current: $CURRENT -> $GEN_NAME"
echo "Index: $CURRENT/$INDEX_NAME"
echo "Receipts directory (empty): $CURRENT/receipts"
if [[ "$FONT_MANIFEST_JSON" == '"none"' ]]; then
  echo 'Font manifest: none (HWP_CERT_FONT_DIR unset; certify will find no fonts)'
else
  echo "Font manifest: $CURRENT/fonts (pinned in every policy)"
fi
echo
echo 'After a real Hancom observation, write that artifact its receipt at the path'
echo 'its index row names, then prove the binding with one command per artifact:'
echo "  ahwp certify $CURRENT/<artifact> \\"
echo "    --policy $CURRENT/<artifact>.policy.json \\"
echo '    --report <a fresh report directory>'
echo 'The receipt binding is the "hancom_open" check in that report.'
echo
outcome_summary
echo 'No Hancom observation and no pass receipt was created by this run.'

# A published-but-incomplete run gets its own exit status. Sharing 0 with a
# clean pass is how "we shipped with three known failures" becomes "we shipped
# green" one release later.
if [[ ${#KNOWN_FAILURES[@]} -gt 0 || ${#SKIPS[@]} -gt 0 ]]; then
  echo 'Exit 3: the index says "clean": false. This run is not a clean pass.'
  exit 3
fi
exit 0
