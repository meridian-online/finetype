#!/usr/bin/env bash
# Tests for download-model.sh model-name resolution logic.
#
#   (a) FINETYPE_CI_MODEL set + non-empty → resolves to env var value
#   (b) FINETYPE_CI_MODEL="" (empty)      → falls back to models/default
#   (c) env var unset + models/default missing → exits non-zero with error
#   (d) FINETYPE_CI_MODEL whitespace-only  → treated as unresolvable
#
# Cases (a) and (b) stub curl to avoid network hits — the point is to exercise
# the resolution block, not to actually download a model. The test extracts
# the resolution block from download-model.sh and runs it in isolation.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
DOWNLOAD_SCRIPT="${SCRIPT_DIR}/download-model.sh"

if [ ! -f "${DOWNLOAD_SCRIPT}" ]; then
  echo "ERROR: download-model.sh not found at ${DOWNLOAD_SCRIPT}" >&2
  exit 1
fi

# ──────────────────────────────────────────────────────────────────────────
# Test harness — runs the resolution block in a temp dir, captures stdout,
# stderr, and exit code.
# ──────────────────────────────────────────────────────────────────────────

PASS=0
FAIL=0

# Extract just the resolution block — everything from `set -euo pipefail` down
# to the `echo "Active model: ..."` line. This avoids actually downloading
# anything while exercising the real script text.
extract_resolution_block() {
  awk '
    /^set -euo pipefail$/ { found=1 }
    found { print }
    /^echo "Active model:/ { print "exit 0"; exit }
  ' "${DOWNLOAD_SCRIPT}"
}

RESOLUTION_BLOCK=$(extract_resolution_block)
if [ -z "${RESOLUTION_BLOCK}" ]; then
  echo "ERROR: could not extract resolution block from download-model.sh" >&2
  exit 1
fi

run_case() {
  local name="$1"
  local expected_status="$2"
  local expected_stdout_pattern="$3"
  local expected_stderr_pattern="$4"
  # Remaining args are env assignments, passed to `env`.
  shift 4

  local workdir
  workdir=$(mktemp -d)
  # Optional setup hook: if first remaining arg starts with "SETUP:", it's a
  # shell command to run inside the workdir before the resolution block.
  if [ $# -gt 0 ] && [[ "$1" == SETUP:* ]]; then
    (cd "${workdir}" && bash -c "${1#SETUP:}")
    shift
  fi

  local stdout_file="${workdir}/stdout"
  local stderr_file="${workdir}/stderr"
  local status=0
  # Run the extracted resolution block in the workdir with the given env.
  (cd "${workdir}" && env -i HOME="${HOME}" PATH="${PATH}" "$@" bash -c "${RESOLUTION_BLOCK}") \
    >"${stdout_file}" 2>"${stderr_file}" || status=$?

  local stdout_content stderr_content
  stdout_content=$(cat "${stdout_file}")
  stderr_content=$(cat "${stderr_file}")

  local ok=true
  if [ "${status}" != "${expected_status}" ]; then
    ok=false
    echo "  [FAIL] ${name}: expected exit ${expected_status}, got ${status}"
  fi
  if [ -n "${expected_stdout_pattern}" ] && ! grep -qE "${expected_stdout_pattern}" <<<"${stdout_content}"; then
    ok=false
    echo "  [FAIL] ${name}: stdout did not match /${expected_stdout_pattern}/"
    echo "    stdout: ${stdout_content}"
  fi
  if [ -n "${expected_stderr_pattern}" ] && ! grep -qE "${expected_stderr_pattern}" <<<"${stderr_content}"; then
    ok=false
    echo "  [FAIL] ${name}: stderr did not match /${expected_stderr_pattern}/"
    echo "    stderr: ${stderr_content}"
  fi

  if ${ok}; then
    echo "  [PASS] ${name}"
    PASS=$((PASS + 1))
  else
    FAIL=$((FAIL + 1))
  fi

  rm -rf "${workdir}"
}

echo "Running download-model.sh resolution tests..."
echo

# Case (a): FINETYPE_CI_MODEL set, models/default missing → uses env var.
run_case "a_env_var_wins" \
  "0" "^Active model: sherlock-v16$" "" \
  FINETYPE_CI_MODEL=sherlock-v16

# Case (b): FINETYPE_CI_MODEL empty, models/default symlink exists → falls back.
run_case "b_empty_env_falls_back" \
  "0" "^Active model: sherlock-v14$" "" \
  "SETUP:mkdir -p sherlock-v14 && ln -sfn sherlock-v14 models-default-tmp && mkdir -p models && mv models-default-tmp models/default" \
  FINETYPE_CI_MODEL=""

# Case (c): env var unset, models/default missing → loud error.
run_case "c_unresolvable_errors_loudly" \
  "1" "" "cannot resolve model"

# Case (d): FINETYPE_CI_MODEL whitespace → treated as unresolvable.
run_case "d_whitespace_is_unresolvable" \
  "1" "" "cannot resolve model" \
  FINETYPE_CI_MODEL="   "

# Snapshot fetch: the checked-in validation_snapshot.json must survive a failed
# remote fetch, and a missing one must not fail the download. curl is stubbed.
SNAPSHOT_BLOCK=$(awk '/snapshot-fetch:begin/{f=1;next} /snapshot-fetch:end/{f=0} f' "${DOWNLOAD_SCRIPT}")
run_snapshot_case() {
  local name="$1" stub="$2" pre="$3" expect="$4"
  local workdir; workdir=$(mktemp -d)
  mkdir "${workdir}/bin"
  printf '#!/bin/sh\n%s\n' "${stub}" >"${workdir}/bin/curl"
  chmod +x "${workdir}/bin/curl"
  [ -n "${pre}" ] && printf '%s' "${pre}" >"${workdir}/validation_snapshot.json"
  local status=0
  (cd "${workdir}" && PATH="${workdir}/bin:${PATH}" REPO=x MODEL_DIR=m bash -c "set -e; ${SNAPSHOT_BLOCK}") >/dev/null 2>&1 || status=$?
  local got="<absent>"
  [ -f "${workdir}/validation_snapshot.json" ] && got=$(cat "${workdir}/validation_snapshot.json")
  if [ "${status}" = 0 ] && [ "${got}" = "${expect}" ] && [ ! -e "${workdir}/validation_snapshot.json.part" ]; then
    echo "  [PASS] ${name}"; PASS=$((PASS + 1))
  else
    echo "  [FAIL] ${name}: status ${status}, file '${got}', expected '${expect}'"; FAIL=$((FAIL + 1))
  fi
  rm -rf "${workdir}"
}
run_snapshot_case "e_snapshot_kept_when_remote_404" 'exit 22' "checked-in" "checked-in"
run_snapshot_case "f_snapshot_not_overwritten_by_remote" 'echo remote >"$5"; exit 0' "checked-in" "checked-in"
run_snapshot_case "g_snapshot_absent_remote_404_ok" 'exit 22' "" "<absent>"
run_snapshot_case "h_snapshot_fetched_when_absent" 'while [ $# -gt 0 ]; do [ "$1" = -o ] && out="$2"; shift; done; echo remote >"$out"' "" "remote"

# Revision pin: every URL is built on the commit .github/model-revision names,
# so a re-upload to the model repository cannot change what CI downloads.
REVISION_BLOCK=$(awk '/revision-resolve:begin/{f=1;next} /revision-resolve:end/{f=0} f' "${DOWNLOAD_SCRIPT}")
COMMITTED_REVISION_FILE="${SCRIPT_DIR}/../model-revision"
run_revision_case() {
  # The block finds model-revision one directory above the script that holds it,
  # so it runs as workdir/scripts/block.sh and the file goes in workdir.
  local name="$1" expected_status="$2" pattern="$3" file_src="$4"
  shift 4
  local workdir; workdir=$(mktemp -d)
  mkdir "${workdir}/scripts"
  [ -n "${file_src}" ] && cp "${file_src}" "${workdir}/model-revision"
  printf 'set -euo pipefail\n%s\necho "URL ${REPO}"\n' "${REVISION_BLOCK}" >"${workdir}/scripts/block.sh"
  local status=0 out
  out=$(cd "${workdir}" && env -i HOME="${HOME}" PATH="${PATH}" "$@" \
    bash scripts/block.sh 2>&1) || status=$?
  if [ "${status}" = "${expected_status}" ] && grep -qE "${pattern}" <<<"${out}"; then
    echo "  [PASS] ${name}"; PASS=$((PASS + 1))
  else
    echo "  [FAIL] ${name}: status ${status}, output: ${out}"; FAIL=$((FAIL + 1))
  fi
  rm -rf "${workdir}"
}
COMMITTED_REVISION=$(grep -v '^[[:space:]]*#' "${COMMITTED_REVISION_FILE}" | tr -d '[:space:]')
run_revision_case "i_committed_revision_is_used" \
  "0" "^URL https://huggingface.co/meridian-online/finetype-model/resolve/${COMMITTED_REVISION}$" \
  "${COMMITTED_REVISION_FILE}"
run_revision_case "j_branch_name_refused" \
  "1" "not a 40-character commit id" "" \
  FINETYPE_MODEL_REVISION=main
run_revision_case "k_missing_file_refused" \
  "1" "not a 40-character commit id" ""
run_revision_case "l_env_commit_overrides_file" \
  "0" "/resolve/0123456789abcdef0123456789abcdef01234567$" "${COMMITTED_REVISION_FILE}" \
  FINETYPE_MODEL_REVISION=0123456789abcdef0123456789abcdef01234567
if grep -n 'resolve/main' "${DOWNLOAD_SCRIPT}"; then
  echo "  [FAIL] m_no_url_on_main: download-model.sh still builds a URL on main"; FAIL=$((FAIL + 1))
else
  echo "  [PASS] m_no_url_on_main"; PASS=$((PASS + 1))
fi

echo
echo "Results: ${PASS} passed, ${FAIL} failed"
if [ "${FAIL}" -ne 0 ]; then
  exit 1
fi
