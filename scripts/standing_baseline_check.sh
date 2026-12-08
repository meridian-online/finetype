#!/usr/bin/env bash
# Warn when the corpus-honest gate's standing baseline is stale.
#
# The standing baseline holds the shipped default's composed labels on the stratified
# sample. Any Sharpen rule, taxonomy or model change merged after it was built shows up
# in a later gate run as a transition the gated change did not cause, so the gate returns
# a NO-GO that is not the candidate's. build_standing_baseline.sh writes a provenance
# file next to the parquet naming the newest commit touching the paths that change composed
# labels when it was built; this counts the label-path commits main has gained since and
# warns when there are any.
#
# Advisory only: it never fails the gate. Usage:
#   scripts/standing_baseline_check.sh <baseline.parquet>
BASELINE="$1"
PROV="${BASELINE%.parquet}.provenance.json"
# Paths whose changes move composed labels: engine + rules, taxonomy + label sets, the
# default model pointer.
LABEL_PATHS=(crates labels models/default)

if [[ ! -f "$PROV" ]]; then
    echo "  ⚠️  Standing baseline has no provenance file ($PROV): its build commit is" >&2
    echo "     unknown, so a NO-GO may come from changes merged since it was built." >&2
    echo "     Rebuild it on current main: scripts/build_standing_baseline.sh" >&2
    exit 0
fi

BUILT=$(sed -n 's/.*"commit": *"\([0-9a-f]*\)".*/\1/p' "$PROV")
if grep -q '"dirty": *true' "$PROV"; then
    echo "  ⚠️  Standing baseline was built from a checkout with uncommitted or untracked changes" >&2
    echo "     under crates/, labels/ or models/default, so its labels may match no commit on main." >&2
fi
if grep -q '"commit": *"unknown"' "$PROV"; then
    echo "  ⚠️  Standing baseline was built from a binary passed in by path, so the commit its" >&2
    echo "     labels reflect is unknown; a NO-GO may come from changes it lacks." >&2
    exit 0
fi
if [[ -z "$BUILT" ]] || ! git cat-file -e "${BUILT}^{commit}" 2>/dev/null; then
    echo "  ⚠️  Standing baseline names label-path commit '${BUILT:-?}', which this checkout" >&2
    echo "     does not have; cannot tell whether it is stale." >&2
    exit 0
fi

# The candidate inherits main up to where it branched; the baseline must contain every
# label-moving change up to that point. Count the ones it is missing.
FORK=$(git merge-base HEAD origin/main 2>/dev/null || git rev-parse HEAD)
echo "  standing baseline reflects label-path commit ${BUILT:0:10} (built $(sed -n 's/.*"built_at": *"\([^"]*\)".*/\1/p' "$PROV"))" >&2
if ! git merge-base --is-ancestor "$BUILT" "$FORK"; then
    echo "  ⚠️  The baseline's label-path commit is not on this branch's main history (built from" >&2
    echo "     a branch, or main has moved past a rebuild this branch lacks). Rebuild on" >&2
    echo "     current main: scripts/build_standing_baseline.sh" >&2
    exit 0
fi
N=$(git rev-list --count "$BUILT..$FORK" -- "${LABEL_PATHS[@]}")
if [[ "$N" -gt 0 ]]; then
    echo "  ⚠️  ${N} commit(s) touching ${LABEL_PATHS[*]} landed on main after the baseline" >&2
    echo "     was built. Triggers on labels the candidate does not touch are likely theirs," >&2
    echo "     not the candidate's. Rebuild on current main: scripts/build_standing_baseline.sh" >&2
fi
exit 0
