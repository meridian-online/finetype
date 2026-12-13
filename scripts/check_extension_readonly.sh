#!/usr/bin/env bash
# The table macros are built in: there on a read-only database, and never
# written into a database file.
#
# The extension registers finetype_validate, finetype_profile and
# finetype_package_labels through DuckDB's C API, which makes them system
# catalog entries. Builds up to 0.6.68 created them with CREATE OR REPLACE
# MACRO on the database being opened instead: a read-only open had none of
# them, and a read-write open stored a copy in the file. This checks three
# things:
#
#   1. a read-only open loads the extension, a scalar runs (finetype_version),
#      and all three table macros are there;
#   2. a read-write open has all three too;
#   3. after that read-write open, the database file holds no finetype macro:
#      opened without the extension, it lists none.
#
# Usage: scripts/check_extension_readonly.sh [path/to/finetype.duckdb_extension]
# Needs the duckdb CLI on PATH. No model: LOAD alone exercises the entry point.
set -euo pipefail

ext="${1:-target/release/finetype.duckdb_extension}"
if [[ ! -f "$ext" ]]; then
  echo "error: no extension at $ext; run make build-extension first" >&2
  exit 2
fi
ext="$(cd "$(dirname "$ext")" && pwd)/$(basename "$ext")"

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
db="$work/analyst.duckdb"

# -no-agent keeps the CLI's agent-mode output off; -init /dev/null skips any
# user rc file, so the output is only what the query prints.
duck() { duckdb -no-agent -init /dev/null -noheader -csv "$@"; }

duck "$db" -c "CREATE TABLE t AS SELECT 'a@b.com' AS email;" >/dev/null

macros="SELECT count(*) FROM duckdb_functions() WHERE function_type = 'table_macro' AND function_name IN ('finetype_validate', 'finetype_profile', 'finetype_package_labels');"

fail=0

# 1: read-only open.
set +e
ro_out="$(duck -unsigned -readonly "$db" -c "LOAD '$ext'; SELECT finetype_version() IS NOT NULL; $macros" 2>&1)"
ro_status=$?
set -e
if [[ $ro_status -ne 0 || "$ro_out" != $'true\n3' ]]; then
  echo "FAIL: read-only open with LOAD exited $ro_status and printed:" >&2
  echo "$ro_out" >&2
  echo "expected finetype_version() to run (true) and all three table macros (3)" >&2
  fail=1
else
  echo "ok: read-only open loads; finetype_version runs; all three table macros are there"
fi

# 2: read-write open.
set +e
rw_out="$(duck -unsigned "$db" -c "LOAD '$ext'; $macros SELECT count(*) FROM duckdb_functions() WHERE function_name LIKE 'ft\_%' ESCAPE '\';" 2>&1)"
rw_status=$?
set -e
if [[ $rw_status -ne 0 || "$rw_out" != $'3\n0' ]]; then
  echo "FAIL: read-write open exited $rw_status and printed:" >&2
  echo "$rw_out" >&2
  echo "expected all three table macros registered (3) and no ft_ functions (0)" >&2
  fail=1
else
  echo "ok: read-write open has finetype_validate, finetype_profile and finetype_package_labels, and no ft_ functions"
fi

# 3: nothing was stored. Without the extension loaded, the file lists no
# finetype function of any kind.
set +e
stored_out="$(duck "$db" -c "SELECT count(*) FROM duckdb_functions() WHERE function_name LIKE 'finetype%' OR function_name LIKE 'ft\_%' ESCAPE '\';" 2>&1)"
stored_status=$?
set -e
if [[ $stored_status -ne 0 || "$stored_out" != "0" ]]; then
  echo "FAIL: the database file was read without the extension, exited $stored_status and printed:" >&2
  echo "$stored_out" >&2
  echo "expected no finetype macro stored in the file (0)" >&2
  fail=1
else
  echo "ok: the read-write open stored no finetype macro in the database file"
fi

exit $fail
