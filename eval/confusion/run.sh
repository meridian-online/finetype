#!/usr/bin/env bash
# Measure one confusable group's confusion breakdown.
#
# Usage:
#   eval/confusion/run.sh <group>            e.g. eval/confusion/run.sh epoch
#   FINETYPE=/path/to/finetype eval/confusion/run.sh epoch
#
# Profiles every column in eval/confusion/<group>/manifest.csv through
# eval/profile_eval.sh (the same profiling and ground-truth phases as the
# headline profile eval), scores them with eval/confusion/confusion.sql, and
# writes into eval/confusion/<group>/:
#
#   confusion.csv   true type x predicted type, column counts and shares
#   summary.csv     per true type: columns, correct, recall, 95% Wilson interval
#   by_stratum.csv  the confusion per fixture stratum, when the group has a
#                   strata.csv naming each column's stratum
#   provenance.txt  the binary, taxonomy and fixture the figures came from
#
# FINETYPE defaults to target/release/finetype, as in profile_eval.sh. Point it
# at a tagged release binary when the figures are meant for publication.
#
# finetype reads its taxonomy from ./labels and its model from FINETYPE_MODEL
# or ./models/default when they exist, and from the copies built into the
# binary otherwise. So profiling runs in an empty temporary directory with
# FINETYPE_MODEL unset: a release binary then measures its own taxonomy and
# model, not whatever this checkout holds.

set -euo pipefail

GROUP="${1:-}"
if [ -z "$GROUP" ]; then
    echo "Usage: $0 <group>   (a directory under eval/confusion/ with a manifest.csv)"
    exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../.." && pwd)"
GROUP_DIR="$SCRIPT_DIR/$GROUP"
MANIFEST="$GROUP_DIR/manifest.csv"

if [ ! -f "$MANIFEST" ]; then
    echo "ERROR: no manifest at $MANIFEST"
    exit 1
fi

FINETYPE="${FINETYPE:-$REPO_ROOT/target/release/finetype}"
# Profiling runs from a temporary directory, so a relative path must be
# resolved here, where it was given.
if [[ "$FINETYPE" != /* ]]; then
    if [ ! -x "$FINETYPE" ]; then
        echo "ERROR: FINETYPE=$FINETYPE is not an executable relative to $(pwd)"
        exit 1
    fi
    FINETYPE="$(cd "$(dirname "$FINETYPE")" && pwd)/$(basename "$FINETYPE")"
fi
export FINETYPE

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

unset FINETYPE_MODEL
mkdir "$WORK/out" "$WORK/cwd"
cd "$WORK/cwd"
EVAL_OUTPUT_DIR="$WORK/out" EVAL_SQL="$SCRIPT_DIR/confusion.sql" \
    "$REPO_ROOT/eval/profile_eval.sh" "$MANIFEST"
# Still in the empty directory, so the provenance probe below also reports
# the binary's built-in taxonomy and model.

# Results go to a staging directory first and move into the group's
# directory only once every step has succeeded, so a failed run leaves the
# committed files untouched. -init /dev/null keeps a user's ~/.duckdbrc
# (.timer on, .headers off) out of the CSVs.
STAGE="$WORK/stage"
mkdir "$STAGE"
query() {
    EVAL_OUTPUT_DIR="$WORK/out" duckdb -no-agent -init /dev/null -csv \
        -c ".read $SCRIPT_DIR/confusion.sql" "$@"
}
# A profile failure drops its columns; confusion.sql reports each annotated
# column with no prediction as "(not profiled)". A run with any is not fit to
# publish. Counting in the join, not in lines, holds for files with several
# columns or with columns the manifest does not annotate.
EXPECTED=$(($(wc -l < "$MANIFEST") - 1))
MISSING=$(query -noheader -c "SELECT count(*) FROM scored WHERE predicted_type = '(not profiled)'")
if [ "$MISSING" -ne 0 ]; then
    echo "ERROR: $MISSING of $EXPECTED annotated columns were not profiled; not writing results"
    exit 1
fi

query -c "SELECT * FROM confusion" > "$STAGE/confusion.csv"
query -c "SELECT * FROM summary" > "$STAGE/summary.csv"
if [ -f "$GROUP_DIR/strata.csv" ]; then
    CONFUSION_STRATA="$GROUP_DIR/strata.csv" query \
        -c ".read $SCRIPT_DIR/by_stratum.sql" -c "SELECT * FROM by_stratum" \
        > "$STAGE/by_stratum.csv"
fi

# finetype names on stderr how many classes its model has and how many types
# its taxonomy holds, which tells the binary's built-in copies from a
# checkout's. (Its "Loading model from" line names models/default even when
# that directory is absent and the built-in model is used, so it is not kept.)
FIRST_FILE=$(awk -F, 'NR == 2 { print $2 }' "$MANIFEST")
case "$FIRST_FILE" in /*) ;; *) FIRST_FILE="$REPO_ROOT/$FIRST_FILE" ;; esac
PROBE=$("$FINETYPE" profile -f "$FIRST_FILE" -o json 2>&1 >/dev/null || true)
MODEL=$(echo "$PROBE" | grep -m1 'Loaded multi-branch' || echo "no model line printed")
TAXONOMY=$(echo "$PROBE" | grep -m1 'Loaded taxonomy' || echo "no taxonomy line printed")

sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
# The fixture hash covers every data file the manifest names plus strata.csv,
# so changed values change it even when the manifest is byte-identical.
fixture_sha256() {
    {
        awk -F, 'NR > 1 { print $2 }' "$MANIFEST" | while read -r f; do
            case "$f" in /*) ;; *) f="$REPO_ROOT/$f" ;; esac
            echo "$(sha256 "$f") $(basename "$f")"
        done
        if [ -f "$GROUP_DIR/strata.csv" ]; then
            echo "$(sha256 "$GROUP_DIR/strata.csv") strata.csv"
        fi
    } | LC_ALL=C sort | shasum -a 256 | cut -d' ' -f1
}
{
    echo "measured: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "finetype: $("$FINETYPE" --version | head -1)"
    echo "binary_sha256: $(sha256 "$FINETYPE")"
    echo "taxonomy: $TAXONOMY"
    echo "model: $MODEL"
    echo "working_directory: empty temporary directory, FINETYPE_MODEL unset"
    echo "manifest_sha256: $(sha256 "$MANIFEST")"
    echo "fixture_sha256: $(fixture_sha256)"
    echo "columns: $EXPECTED"
} > "$STAGE/provenance.txt"

# Every step has succeeded. A group without strata gets no by_stratum.csv,
# so drop one an earlier run left, or it would sit beside provenance that
# no longer covers it.
[ -f "$GROUP_DIR/strata.csv" ] || rm -f "$GROUP_DIR/by_stratum.csv"
mv "$STAGE"/* "$GROUP_DIR/"

echo ""
cat "$GROUP_DIR/summary.csv"
