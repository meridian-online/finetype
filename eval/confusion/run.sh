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
#   provenance.txt  the binary, model and fixture the figures came from
#
# FINETYPE defaults to target/release/finetype, as in profile_eval.sh. Point it
# at a tagged release binary when the figures are meant for publication.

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
export FINETYPE

WORK="$(mktemp -d)"
trap 'rm -rf "$WORK"' EXIT

cd "$REPO_ROOT"
EVAL_OUTPUT_DIR="$WORK" EVAL_SQL="$SCRIPT_DIR/confusion.sql" \
    "$REPO_ROOT/eval/profile_eval.sh" "$MANIFEST"

# A profile failure drops its column; confusion.sql reports it as
# "(not profiled)", but a run with any failure is not fit to publish.
EXPECTED=$(($(wc -l < "$MANIFEST") - 1))
GOT=$(($(wc -l < "$WORK/profile_results.csv") - 1))
if [ "$GOT" -ne "$EXPECTED" ]; then
    echo "ERROR: $GOT of $EXPECTED columns profiled; not writing results"
    exit 1
fi

query() {
    EVAL_OUTPUT_DIR="$WORK" duckdb -no-agent -csv \
        -c ".read $SCRIPT_DIR/confusion.sql" -c "$1"
}
query "SELECT * FROM confusion" > "$GROUP_DIR/confusion.csv"
query "SELECT * FROM summary" > "$GROUP_DIR/summary.csv"

sha256() { shasum -a 256 "$1" | cut -d' ' -f1; }
{
    echo "measured: $(date -u +%Y-%m-%dT%H:%M:%SZ)"
    echo "finetype: $("$FINETYPE" --version)"
    echo "binary_sha256: $(sha256 "$FINETYPE")"
    echo "manifest_sha256: $(sha256 "$MANIFEST")"
    echo "columns: $EXPECTED"
} > "$GROUP_DIR/provenance.txt"

echo ""
cat "$GROUP_DIR/summary.csv"
