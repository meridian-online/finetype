#!/usr/bin/env bash
# scripts/research_potion.sh — spec 2026-06-21 ac-02 (bigger-static embed frontier)
#
# Swap the embed branch for a bigger potion (8M/32M, single- or two-view) and measure
# Sense-vs-Sense + composed vs the m2v-244 baseline (FRESH-vs-FRESH, best-of-3).
#
# The embed is computed in PYTHON (build_ftmb_v5_potion.py) at full width to dodge the
# Rust EMBED_DIM=128 truncation; scoring is OFFLINE via predict_multibranch on a potion
# gold FTMB (native `finetype profile` would truncate). One-variable change: embed only —
# 27 stats, 244 valid, v19 data blend, all identical to m2v-244.
#
# Usage:
#   ./scripts/research_potion.sh                                  # potion-8M single-view
#   ./scripts/research_potion.sh --potion minishlab/potion-base-32M --config models/m2v32m-244-config.json --tag m2v32m
#   ./scripts/research_potion.sh --potion minishlab/potion-base-4M --two-view minishlab/potion-base-32M \
#        --config models/m2v-tv-4m32m-244-config.json --tag m2v-tv-4m32m
#   ./scripts/research_potion.sh --score-only        # reuse models, just rescore
#   # the live taxonomy (259 text-classifiable leaves, ceding 6 DuckDB-native leaves):
#   ./scripts/research_potion.sh --config models/m2v8m-259-config.json \
#        --cede-labels labels/duckdb_native_ceded.txt \
#        --distilled-cap 2000 \
#        --type-cap representation.text.entity_name=5000 \
#        --type-cap representation.text.plain_text=4000 \
#        --tag m2v8m259cap2k
#   # --distilled-cap N and repeatable --type-cap LABEL=N apply when STEP 1 builds
#   # the FTMB; when reusing an existing FTMB, requested caps are checked against
#   # its companion .manifest.json so a cap mismatch fails instead of training the
#   # wrong corpus silently.
#
# The run is forced offline, so the potion must already be in the Hugging Face cache.
#
# The training file is output/multibranch-training/<tag>-<valid_dim>.ftmb, where
# valid_dim is the config's label count.
#
# Validation rules: the training file's validation features are computed under the
# rules in labels/ when STEP 1 builds it, so STEP 1 also writes
# "$FTMB.validation_snapshot.json" beside it, and each trained model gets a copy of
# that file (its keys checked against the injected type_index_keys), not a fresh
# snapshot taken after training. A reused $FTMB is refused when the sidecar is
# missing or differs from a fresh snapshot of the live labels, since its features
# were then computed under other rules. Set ALLOW_STALE_FTMB=1 to proceed anyway:
# with a recorded sidecar, each model gets that sidecar and the keys in it (the
# ones the file was built with); with none, each gets a snapshot of the live
# labels, which its training features may not match.
#
# STEP 3 scores against a gold FTMB, whose validation features also come from the
# live labels, so it records them in "$GOLDFTMB.validation_snapshot.json" and that
# record must equal the training FTMB's. The training record is checked before the
# gold FTMB is built: when the live labels no longer hold the training rules, a
# gold FTMB built now could never match, so the run stops. Set ALLOW_STALE_FTMB=1
# to build and score anyway, or build the gold FTMB from a checkout of the
# training commit. Deleting the gold FTMB to rebuild it helps only when its record
# is missing or stale and the live labels still hold the training rules.
#
# --score-only refuses a tag whose training FTMB has no rules record unless
# ALLOW_STALE_FTMB=1, which scores without the gold record check. A missing keys
# file ("$FTMB.type_index_keys.json") is rebuilt from the type_index_keys in the
# first models/${TAG}-s*/config.json that has them, else derived from the binary.
set -eo pipefail
cd "$(cd "$(dirname "$0")/.." && pwd)"

# Models are fully cached. Force OFFLINE so model2vec's load never makes a network call —
# a flaky HF check hung the first 8M run (main thread blocked on a lock, socket CLOSE_WAIT).
# PYTHONUNBUFFERED so the builder's progress prints are visible through the tee pipe.
export HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1 HF_HUB_DISABLE_TELEMETRY=1 PYTHONUNBUFFERED=1

PY="eval/gittables/.venv/bin/python"
BIN="./target/release/finetype"
PM="./target/release/predict_multibranch"
GOLD="eval/gold/gold_corpus.tsv"
COLS="eval/gittables/corpus_pass/columns.parquet"

POTION="minishlab/potion-base-8M"
TWO_VIEW=""
CONFIG="models/m2v8m-244-config.json"
CEDE_LABELS=""
DISTILLED_CAP=""
TYPE_CAPS=()
TAG="m2v8m"
WORKERS="${WORKERS:-8}"
EPOCHS=100
SCORE_ONLY=false
SEEDS=(42 43 44)
# Override seeds via env for a fast 1-seed pilot, e.g. OVERRIDE_SEEDS="42".
[[ -n "${OVERRIDE_SEEDS:-}" ]] && read -ra SEEDS <<< "$OVERRIDE_SEEDS"

# Per-value attention (choice 0106): when > 0, the builder stores up to this many
# raw value strings per record and writes FTMB v6 instead of v5. 0 = off.
STORE_VALUES="${STORE_VALUES:-0}"
# Local model2vec dir the trainer uses to encode the v6 value strings into per-value
# embeddings (must match the value-branch encoder; potion-8M is staged at models/m2v8m).
VALUE_ENCODER="${VALUE_ENCODER:-models/m2v8m}"

# baseline (ac-01): m2v-244-s44 native Sense 0.521 / composed 0.769
BASE_SENSE="0.521"; BASE_COMPOSED="0.769"

while [[ $# -gt 0 ]]; do
  case "$1" in
    --potion)     POTION="$2"; shift 2 ;;
    --two-view)   TWO_VIEW="$2"; shift 2 ;;
    --config)        CONFIG="$2"; shift 2 ;;
    --cede-labels)   CEDE_LABELS="$2"; shift 2 ;;
    --distilled-cap) DISTILLED_CAP="$2"; shift 2 ;;
    --type-cap)      TYPE_CAPS+=("$2"); shift 2 ;;
    --tag)           TAG="$2"; shift 2 ;;
    --epochs)     EPOCHS="$2"; shift 2 ;;
    --score-only) SCORE_ONLY=true; shift ;;
    -h|--help)    sed -n '2,/^set -/p' "$0" | grep '^#' | sed -E 's/^# ?//'; exit 0 ;;
    *) echo "Unknown option: $1" >&2; exit 1 ;;
  esac
done

GOLDFTMB="output/embed-frontier/gold_${TAG}.ftmb"
RESULT="output/embed-frontier/ac02_${TAG}_result.md"
LOG="output/embed-frontier/research_${TAG}.log"
mkdir -p output/embed-frontier output/multibranch-training
exec > >(tee -a "$LOG") 2>&1

EXPECT_EMBED=$("$PY" -c "import json;print(json.load(open('$CONFIG'))['embed_dim'])")
# Taxonomy width comes from the config (244 for the shipped m2v8m era, 247 from the
# 2026-07 recovery-leaf additions onward) so the gates track the recipe, not a constant.
EXPECT_VALID=$("$PY" -c "import json;print(json.load(open('$CONFIG'))['valid_dim'])")
# The training file is named for its label count, so a build at one taxonomy width
# cannot reuse or overwrite a file built at another.
FTMB="output/multibranch-training/${TAG}-${EXPECT_VALID}.ftmb"
TV_ARG=(); [[ -n "$TWO_VIEW" ]] && TV_ARG=(--two-view "$TWO_VIEW")
CEDE_ARG=(); [[ -n "$CEDE_LABELS" ]] && CEDE_ARG=(--cede-labels "$CEDE_LABELS")
CAP_ARGS=()
[[ -n "$DISTILLED_CAP" ]] && CAP_ARGS+=(--distilled-cap "$DISTILLED_CAP")
for tc in "${TYPE_CAPS[@]}"; do CAP_ARGS+=(--type-cap "$tc"); done

echo "================ POTION RESEARCH RUN [$TAG] — $(date) ================"
echo " potion: $POTION ${TWO_VIEW:+++ $TWO_VIEW}"
echo " config: $CONFIG (embed_dim=$EXPECT_EMBED)   seeds: ${SEEDS[*]}   epochs: $EPOCHS"
[[ -n "$DISTILLED_CAP" || ${#TYPE_CAPS[@]} -gt 0 ]] && \
  echo " caps:   distilled_cap=${DISTILLED_CAP:-600}   type_caps=${TYPE_CAPS[*]:-none}"
echo " baseline m2v-244-s44: Sense $BASE_SENSE / composed $BASE_COMPOSED"

echo "--- STEP 0: build metal binaries ---"
cargo build --bin finetype -p finetype-cli --no-default-features --features metal --release
cargo build --bin predict_multibranch -p finetype-train --no-default-features --features metal --release
LIVE_TAX=$("$BIN" taxonomy 2>/dev/null | grep -cE "^[a-z]")
[[ "$LIVE_TAX" == "$EXPECT_VALID" ]] || { echo "FAIL: live taxonomy $LIVE_TAX != config valid_dim $EXPECT_VALID"; exit 1; }
for f in "$CONFIG" "$GOLD" "$COLS"; do [[ -e "$f" ]] || { echo "FAIL: missing $f"; exit 1; }; done
[[ -z "$CEDE_LABELS" || -f "$CEDE_LABELS" ]] || { echo "FAIL: missing $CEDE_LABELS"; exit 1; }

if [[ "$SCORE_ONLY" != "true" ]]; then
  echo "--- STEP 1: build training FTMB (potion embed, full width) ---"
  SV_ARG=(); [[ "$STORE_VALUES" -gt 0 ]] && SV_ARG=(--store-values "$STORE_VALUES")
  [[ "$STORE_VALUES" -gt 0 ]] && echo "  per-value attention: storing $STORE_VALUES values/record (FTMB v6)"
  SNAP_BIN=(cargo run -q -p finetype-build-tools --bin write_validation_snapshot --)
  SIDECAR="$FTMB.validation_snapshot.json"
  KEYS_FILE="$FTMB.type_index_keys.json"
  echo '["test"]' | "$BIN" extract-features --json --header "test" --validation 2>/dev/null | \
    "$PY" -c "import json,sys; print(json.dumps(json.load(sys.stdin)['type_index_keys']))" > "$KEYS_FILE" \
    || { echo "FAIL: cannot derive type_index_keys from $BIN"; exit 1; }
  if [[ ! -f "$FTMB" ]]; then
    # Freeze the rules first (a rule that does not compile fails before the build),
    # then refuse the build if labels/ changed while it ran.
    "${SNAP_BIN[@]}" --keys-from "$KEYS_FILE" --out "$SIDECAR"
    "$PY" scripts/build_ftmb_v5_potion.py --potion "$POTION" "${TV_ARG[@]}" "${SV_ARG[@]}" "${CEDE_ARG[@]}" "${CAP_ARGS[@]}" --output "$FTMB" --workers "$WORKERS"
    "${SNAP_BIN[@]}" --keys-from "$KEYS_FILE" --check "$SIDECAR" \
      || { echo "FAIL: labels/ changed while $FTMB was being built, so its features and $SIDECAR disagree. Delete both and rerun."; exit 1; }
  elif ! "${SNAP_BIN[@]}" --keys-from "$KEYS_FILE" --check "$SIDECAR"; then
    if [[ "${ALLOW_STALE_FTMB:-}" == "1" ]]; then
      if [[ -f "$SIDECAR" ]]; then
        echo "WARN: $FTMB was built under other validation rules; ALLOW_STALE_FTMB=1, proceeding with its recorded snapshot $SIDECAR and the keys in it"
        # The keys the FTMB was built with are the sidecar's, not the live binary's.
        "$PY" -c "import json,sys; json.dump(json.load(open(sys.argv[1]))['keys'], open(sys.argv[2],'w'))" "$SIDECAR" "$KEYS_FILE"
      else
        echo "WARN: $FTMB has no recorded snapshot; ALLOW_STALE_FTMB=1, proceeding with a snapshot of the live labels, which its features may not match"
        SIDECAR=""
      fi
    else
      echo "FAIL: $FTMB has no validation snapshot matching the live labels, so its validation"
      echo "      features come from other rules. Delete it to rebuild, or set ALLOW_STALE_FTMB=1."
      exit 1
    fi
  fi
  if [[ -f "$FTMB" ]]; then
    MANIFEST="${FTMB%.ftmb}.manifest.json"
    "$PY" - "$MANIFEST" "$DISTILLED_CAP" "${TYPE_CAPS[@]}" <<'PYCAP'
import json, pathlib, sys
manifest_path = pathlib.Path(sys.argv[1])
req_cap = sys.argv[2]
effective_cap = int(req_cap) if req_cap else 600
if effective_cap < 0:
    print(f"FAIL: --distilled-cap must be >= 0, got {effective_cap}", file=sys.stderr)
    sys.exit(1)
req_types = {}
for spec in sys.argv[3:]:
    lbl, sep, val = spec.partition("=")
    if not sep or not lbl or not val.isdigit() or int(val) <= 0:
        print(f"FAIL: --type-cap expects LABEL=N with N > 0, got {spec!r}", file=sys.stderr)
        sys.exit(1)
    req_types[lbl] = int(val)
if effective_cap == 0 and req_types:
    print("FAIL: --type-cap requires a positive --distilled-cap (got --distilled-cap 0)", file=sys.stderr)
    sys.exit(1)
if not manifest_path.exists():
    print(f"WARN: {manifest_path} missing; cannot verify cap config against existing FTMB", file=sys.stderr)
    sys.exit(0)
m = json.loads(manifest_path.read_text())
if "distilled_cap" not in m:
    print(f"WARN: {manifest_path} predates distilled_cap recording; cannot verify distilled_cap on reuse", file=sys.stderr)
else:
    got_cap = m.get("distilled_cap")
    if got_cap != effective_cap:
        print(f"FAIL: existing FTMB manifest has distilled_cap={got_cap}, requested effective --distilled-cap {effective_cap}. Pass matching cap flags, use a new --tag, or delete the FTMB to rebuild.", file=sys.stderr)
        sys.exit(1)
if "type_cap_overrides" not in m:
    if req_types:
        print(f"WARN: {manifest_path} predates type_cap_overrides recording; requested --type-cap flags are not applied on reuse", file=sys.stderr)
    else:
        print(f"WARN: {manifest_path} predates type_cap_overrides recording; cannot verify that no per-type caps were applied on reuse", file=sys.stderr)
elif m["type_cap_overrides"] != req_types:
    print(f"FAIL: existing FTMB manifest has type_cap_overrides={m['type_cap_overrides']}, requested {req_types}. Pass matching cap flags, use a new --tag, or delete the FTMB to rebuild.", file=sys.stderr)
    sys.exit(1)
PYCAP
  fi
  # GATE: dims + truncation. A misaligned binary doesn't crash training — it wastes the night.
  VERIFY_OUT=$("$PY" scripts/read_ftmb.py "$FTMB" --stats --verify 2>&1) || { echo "$VERIFY_OUT"; echo "FAIL: read_ftmb verify"; exit 1; }
  echo "$VERIFY_OUT" | grep -q "WARNING: EOF" && { echo "FAIL: FTMB truncated (EOF)"; exit 1; }
  "$PY" - "$FTMB" "$EXPECT_EMBED" "$STORE_VALUES" "$EXPECT_VALID" <<'PYGATE'
import struct, sys
path, expect, store_values = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
expect_valid = int(sys.argv[4])
with open(path, "rb") as f:
    assert f.read(4) == b"FTMB"
    ver, = struct.unpack("<I", f.read(4)); n, = struct.unpack("<Q", f.read(8))
    cd, ed, sd, hd = struct.unpack("<HHHH", f.read(8)); f.read(4); vd, = struct.unpack("<H", f.read(2))
print(f"[gate] v{ver} records={n} char={cd} embed={ed} stats={sd} header={hd} valid={vd}")
assert ed == expect, f"FAIL embed={ed} != config {expect} (truncation?)"
assert sd == 27, f"FAIL stats={sd} != 27"
assert vd == expect_valid, f"FAIL valid={vd} != config valid_dim {expect_valid}"
# per-value attention (choice 0106): a v6 build MUST report stored values, else
# the night trains a value-attention model on empty value lists.
if store_values > 0:
    assert ver == 6, f"FAIL version={ver} != 6 (STORE_VALUES={store_values} but not v6)"
    import subprocess
    out = subprocess.run([sys.executable, "scripts/read_ftmb.py", path, "--records", "20"],
                         capture_output=True, text=True).stdout
    n_with = sum(1 for ln in out.splitlines()
                 if ln.lstrip().startswith("values :") and "n=0 " not in ln)
    assert n_with > 0, "FAIL v6 build stored zero values on all sampled records"
    print(f"[gate] v6 values OK ({n_with}/20 sampled records carry values)")
print("[gate] dims OK")
PYGATE

  echo "--- STEP 2: 3-seed train ---"
  for S in "${SEEDS[@]}"; do
    OUT="models/${TAG}-s${S}"
    SAVED_CONFIG="$OUT/config.json"
    TRAINED_NOW=false
    if [[ -f "$OUT/model.safetensors" ]]; then
      echo "skip training $OUT (exists)"
    else
      TRAINED_NOW=true
      echo "[train] seed $S -> $OUT  ($(date))"
      VE_ARG=(); [[ "$STORE_VALUES" -gt 0 ]] && VE_ARG=(--value-encoder "$VALUE_ENCODER")
      "$BIN" train-multi-branch --data "$FTMB" --output "$OUT" --model-config "$CONFIG" \
        --epochs "$EPOCHS" --batch-size 32 --lr 0.0001 --weight-decay 0.0001 --dropout 0.35 \
        --seed "$S" --head flat --patience 15 "${VE_ARG[@]}" "${CEDE_ARG[@]}"
    fi

    # Post-train (also for an existing model that lacks them): inject type_index_keys
    # (label-order contract for the validation branch at inference). WITHOUT this the
    # native classifier feeds the validation branch zeros and mis-predicts — the bug
    # that made potion-8M look like an 11pp gold regression. Mirrors
    # research_m2v_244.sh. The keys are the ones the training file was built with
    # ($KEYS_FILE), not a fresh derivation, so a labels/ edit mid-run cannot change them.
    if [[ -f "$SAVED_CONFIG" ]] && ! grep -q '"type_index_keys"' "$SAVED_CONFIG"; then
      "$PY" -c "
import json, sys
c=json.load(open(sys.argv[1])); c['type_index_keys']=json.load(open(sys.argv[2]))
json.dump(c,open(sys.argv[1],'w'),indent=2); open(sys.argv[1],'a').write('\n')
print(f'Injected {len(c[\"type_index_keys\"])} type_index_keys')
" "$SAVED_CONFIG" "$KEYS_FILE"
    fi

    # Freeze the validation rules the training file was built under beside
    # config.json, so this model keeps them when labels/ later changes. The sidecar
    # is copied (to models trained in this run) whatever labels/ holds now, once its keys equal the model's.
    if [[ "$TRAINED_NOW" != true && -f "$OUT/model.safetensors" && ! -f "$OUT/validation_snapshot.json" ]]; then
      # Not trained in this run, so this run's sidecar need not describe it.
      echo "WARN: $OUT has no validation_snapshot.json; write one from the labels of its training commit (release skill, step 2b)"
    elif [[ -f "$OUT/model.safetensors" && ! -f "$OUT/validation_snapshot.json" ]] \
        && grep -q '"type_index_keys"' "$SAVED_CONFIG"; then
      if [[ -n "$SIDECAR" ]]; then
        cargo run -q -p finetype-build-tools --bin write_validation_snapshot -- "$OUT" --check-keys "$SIDECAR" \
          || { echo "FAIL: the keys in $SIDECAR differ from $OUT's type_index_keys"; exit 1; }
        cp "$SIDECAR" "$OUT/validation_snapshot.json"
      else
        cargo run -q -p finetype-build-tools --bin write_validation_snapshot -- "$OUT"
      fi
    fi
  done
fi

echo "--- STEP 3: build gold FTMB (potion embed) ---"
SV_ARG=(); [[ "$STORE_VALUES" -gt 0 ]] && SV_ARG=(--store-values "$STORE_VALUES")
# The gold FTMB's validation features come from the live labels too, so it carries
# a rules record like the training FTMB and must match it. The training record is
# checked first, so a gold build that could never match it is not started.
: "${SNAP_BIN=}"; [[ -n "$SNAP_BIN" ]] || SNAP_BIN=(cargo run -q -p finetype-build-tools --bin write_validation_snapshot --)
: "${SIDECAR=$FTMB.validation_snapshot.json}"
KEYS_FILE="${KEYS_FILE:-$FTMB.type_index_keys.json}"
GOLD_SIDECAR="$GOLDFTMB.validation_snapshot.json"
if [[ ! -f "$KEYS_FILE" ]]; then
  # --score-only on a tag trained before keys were recorded: take the keys from the
  # first trained model that has them, else derive them from $BIN as STEP 1 does.
  for S in "${SEEDS[@]}"; do
    "$PY" -c "
import json, sys
k = json.load(open(sys.argv[1])).get('type_index_keys')
if not k: sys.exit(1)
json.dump(k, open(sys.argv[2], 'w'))
" "models/${TAG}-s${S}/config.json" "$KEYS_FILE" 2>/dev/null && break
  done
  if [[ ! -f "$KEYS_FILE" ]]; then
    echo '["test"]' | "$BIN" extract-features --json --header "test" --validation 2>/dev/null | \
      "$PY" -c "import json,sys; print(json.dumps(json.load(sys.stdin)['type_index_keys']))" > "$KEYS_FILE" \
      || { rm -f "$KEYS_FILE"; echo "FAIL: no model config under models/${TAG}-s* has type_index_keys and $BIN cannot derive them"; exit 1; }
  fi
fi

# 3a. The training record: missing, or not the rules in the live labels.
CHECK_GOLD=true
LIVE_MATCHES_TRAINING=false
if [[ -z "$SIDECAR" || ! -f "$SIDECAR" ]]; then
  # No training record to compare with (a tag trained before records existed).
  if [[ "${ALLOW_STALE_FTMB:-}" == "1" ]]; then
    echo "WARN: no training rules record ($FTMB.validation_snapshot.json); ALLOW_STALE_FTMB=1, skipping the gold record check and scoring as before"
    CHECK_GOLD=false
  else
    echo "FAIL: the training FTMB has no rules record ($FTMB.validation_snapshot.json), so no gold FTMB can be shown to match it."
    echo "      ALLOW_STALE_FTMB=1 scores without that check, or write the record from the labels of the training commit."
    exit 1
  fi
elif "${SNAP_BIN[@]}" --keys-from "$KEYS_FILE" --check "$SIDECAR"; then
  LIVE_MATCHES_TRAINING=true
elif [[ ! -f "$GOLDFTMB" ]]; then
  # The gold FTMB would be built under the live labels, whose rules differ from
  # the training rules, so its record could never match: do not build it.
  if [[ "${ALLOW_STALE_FTMB:-}" == "1" ]]; then
    echo "WARN: the live labels differ from the training rules ($SIDECAR); ALLOW_STALE_FTMB=1, building $GOLDFTMB under the live labels and scoring anyway"
  else
    echo "FAIL: the live labels differ from the training rules ($SIDECAR), so a gold FTMB built now cannot match them."
    echo "      ALLOW_STALE_FTMB=1 builds and scores anyway, or build $GOLDFTMB from a checkout of the training commit."
    exit 1
  fi
fi

# 3b. Build the gold FTMB when it is missing.
if [[ ! -f "$GOLDFTMB" ]]; then
  "${SNAP_BIN[@]}" --keys-from "$KEYS_FILE" --out "$GOLD_SIDECAR"
  "$PY" scripts/build_gold_ftmb_potion.py --gold "$GOLD" --columns "$COLS" --binary "$BIN" \
    --potion "$POTION" "${TV_ARG[@]}" "${SV_ARG[@]}" --out "$GOLDFTMB"
  "${SNAP_BIN[@]}" --keys-from "$KEYS_FILE" --check "$GOLD_SIDECAR" \
    || { rm -f "$GOLDFTMB" "$GOLD_SIDECAR"; echo "FAIL: labels/ changed while $GOLDFTMB was being built; deleted it and its record. Rerun."; exit 1; }
fi

# 3c. The gold record must equal the training record.
if [[ "$CHECK_GOLD" == true ]] && ! "$PY" -c "
import json, sys
sys.exit(0 if json.load(open(sys.argv[1])) == json.load(open(sys.argv[2])) else 1)
" "$GOLD_SIDECAR" "$SIDECAR" 2>/dev/null; then
  if [[ "${ALLOW_STALE_FTMB:-}" == "1" ]]; then
    echo "WARN: $GOLDFTMB has no rules record, or one that differs from the training FTMB's; ALLOW_STALE_FTMB=1, scoring anyway"
  elif [[ "$LIVE_MATCHES_TRAINING" == true ]]; then
    echo "FAIL: $GOLDFTMB has no rules record ($GOLD_SIDECAR), or one that differs from $SIDECAR."
    echo "      Delete $GOLDFTMB to rebuild it under the live labels, which match the training rules, or set ALLOW_STALE_FTMB=1."
    exit 1
  else
    echo "FAIL: $GOLDFTMB has no rules record ($GOLD_SIDECAR), or one that differs from $SIDECAR,"
    echo "      and the live labels differ from the training rules too, so a rebuild cannot match them."
    echo "      ALLOW_STALE_FTMB=1 scores anyway, or rebuild $GOLDFTMB from a checkout of the training commit."
    exit 1
  fi
fi

echo "--- STEP 4: score each seed (Sense + composed) ---"
score_one() {  # <preds.tsv> <reframe?> -> headline number
  local preds="$1"; local rf="$2"; rm -f /tmp/potscore/report_*.md 2>/dev/null
  "$PY" scripts/score_gold_anchor.py score --gold "$GOLD" --predictions "$preds" \
    --model-name t --out-dir /tmp/potscore $rf >/dev/null 2>&1 || true
  grep -hE "Headline" /tmp/potscore/report_*.md 2>/dev/null | head -1 | grep -oE "[0-9]+\.[0-9]+" | head -1
}
mkdir -p /tmp/potscore output/embed-frontier/preds
{
echo "# ac-02 [$TAG] — bigger-static embed vs m2v-244 ($(date))"
echo
echo "potion: $POTION ${TWO_VIEW:+++ $TWO_VIEW} | embed_dim $EXPECT_EMBED | Sense-vs-Sense (offline, no truncation)"
echo "baseline m2v-244-s44: Sense $BASE_SENSE / composed $BASE_COMPOSED  (v19: Sense 0.502 / composed 0.793)"
echo
echo "| seed | Sense | composed |"
echo "|---|---|---|"
for S in "${SEEDS[@]}"; do
  OUT="models/${TAG}-s${S}"
  [[ -f "$OUT/model.safetensors" ]] || { echo "| s$S | MISSING | MISSING |"; continue; }
  raw="/tmp/${TAG}_s${S}_raw.tsv"; sense="output/embed-frontier/preds/${TAG}-s${S}_sense.tsv"
  comp="output/embed-frontier/preds/${TAG}-s${S}_composed.tsv"
  PM_VE=(); [[ "$STORE_VALUES" -gt 0 ]] && PM_VE=(--value-encoder "$VALUE_ENCODER")
  "$PM" --model "$OUT" --data "$GOLDFTMB" --out "$raw" "${PM_VE[@]}"
  { echo -e "file_content_sha256\tcolumn_name\tpredicted_label\tconfidence";
    tail -n +2 "$raw" | awk -F'\t' '{split($1,a,"\037"); print a[1]"\t"a[2]"\t"$2"\t"$3}'; } > "$sense"
  s=$(score_one "$sense" ""); c=""
  # A failed compose scores ERR, never the standalone predictions under the composed heading.
  if "$PY" scripts/compose_predictions.py --preds "$sense" --out "$comp" >"/tmp/${TAG}_s${S}_compose.log" 2>&1; then
    c=$(score_one "$comp" "")
  else
    echo "compose failed for s$S: see /tmp/${TAG}_s${S}_compose.log" >&2
  fi
  echo "| s$S | ${s:-ERR} | ${c:-ERR} |"
done
echo
echo "Decision (pre-registered, ac02_readiness.md): GO if best-of-3 Sense > $BASE_SENSE + CI."
echo "Latency: potion encode ~free (~0.5 ms/col flat 4M->32M, prep); native confirm at ship."
echo "Done $(date)"
} | tee "$RESULT"
echo "================ DONE [$TAG] — $RESULT ================"
