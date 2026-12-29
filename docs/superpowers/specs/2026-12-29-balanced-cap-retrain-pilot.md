# Balanced Cap Retrain Pilot Design

## Goal

Remove the `"geography": 3000` domain cap override from `scripts/prepare_multibranch_data.py`, rebuild a single balanced training FTMB on the live taxonomy, and run the 10-epoch destination-drift proxy pre-check plus one full Metal training seed (seed 42) to establish:

1. Whether removing `"geography": 3000` eliminates the December geography over-emission on the fixed 1,000-file drift sample (`city + region + country` back near shipped `m2v8m-s43`'s 374 columns, zero calibrated band trips).
2. Whether composed gold accuracy on `eval/gold/gold_corpus.tsv` recovers to parity with shipped `m2v8m-s43`, specifically checking `representation.identifier.alphanumeric_id` and broad text classes (`word`, `entity_name`, `plain_text`).
3. A clear, evidence-backed verdict on whether to launch the full three-seed retrain (or whether a higher uniform `--distilled-cap` / measured `--type-cap` overrides are needed first).

## Non-goals

- Do not swap `models/default`.
- Do not train seeds 43 and 44 in this change.
- Do not run the full 33k-file corpus-honest gate or paired-disagreement gate in this change (those gate the full three-seed retrain candidate before any default swap).
- Do not add new disambiguation rules, hard negatives, or experimental model architectures.

## Background

The 244-label control seed (`m2v8m244ctrl-s42`, recorded in `docs/retrain-253-campaign.md`) isolated the December geography drift and gold regression to `DOMAIN_CAP_OVERRIDES = {"geography": 3000}` in `scripts/prepare_multibranch_data.py`. Once the December 8 corpus wiring repair made `--distilled-cap 600` bind on `ordered_distilled`, every non-geography class dropped to roughly 900 records (`entity_name` 919, `plain_text` 906, `word` 907, `alphanumeric_id` 728), while `region` (3,319), `city` (3,314) and `country` (3,265) remained 3.6x larger. That inverted the training prior from 1.91:1 text-to-geography to 0.28:1, causing both the 253-label pilot and the 244-label control to trip the calibrated drift band on geography and lose 26 to 34 columns on gold (`word` absorbed by geography, and `alphanumeric_id` collapsing into `word`).

## Design

### 1. Balanced distilled cap in `scripts/prepare_multibranch_data.py`

- Remove `"geography": 3000` from `DOMAIN_CAP_OVERRIDES`, leaving `DOMAIN_CAP_OVERRIDES = {}`. Keep the dictionary and lookup path intact so `cap_distilled_columns` continues to resolve `TYPE_CAP_OVERRIDES` -> `DOMAIN_CAP_OVERRIDES` -> `max_per_type`, with a concise comment explaining why domain-wide geography overrides are not baked in and that per-build overrides belong on `--type-cap LABEL=N`.
- Update `scripts/test_prepare_corpus_wiring.py` with tests proving:
  - geography labels (`geography.location.city`, `geography.location.region`, `geography.location.country`) are capped at `--distilled-cap` identically to non-geography labels;
  - explicit `--type-cap LABEL=N` overrides continue to lift a single targeted label without affecting siblings.

### 2. Live-taxonomy model configuration and DuckDB-native cede list

On `0.6.72`, `labels/definitions_*.yaml` defines 265 labels:

- 259 text-classifiable leaves (the 244 shipped leaves + 9 leaves added through 9 December + 6 timestamp leaves added 10 December);
- 6 DuckDB-native logical-type leaves (`container.array.list`, `container.key_value.map`, `container.object.struct`, `container.object.union`, `container.object.variant`, `geography.format.geometry`), each defined with `validation: null` and `generate: on_request` and explicitly documented as recognised deterministically from DuckDB's logical type rather than text training data (`container.object.union`'s generator emits plain integers and random words).

To train cleanly on the live `0.6.72` binary without leaking synthetic DuckDB display strings into the text classifier:

- Add `labels/duckdb_native_ceded.txt` listing the 6 DuckDB-native leaves (validated by `scripts/test_cede_filter.py`).
- Add `models/m2v8m-259-config.json` with `valid_dim: 265` (matching `finetype extract-features --validation` and `write_validation_snapshot` on `0.6.72`) and `n_classes: 259` (matching the 259 text-classifiable output classes after ceding the 6 DuckDB-native leaves).
- Add optional `--cede-labels PATH` support to `scripts/proxy_pretrain.sh` and `scripts/research_potion.sh` (empty by default, so existing invocations are unchanged) and allow `WORKERS` override in `scripts/research_potion.sh` (default 8) for faster FTMB feature extraction on multi-core hosts.

### 3. Balanced retrain pilot execution and evaluation

Using the `0.6.72` Metal release binary:

1. **Build one balanced FTMB** (`output/multibranch-training/m2v8m259bal-265.ftmb`) via `scripts/build_ftmb_v5_potion.py` (invoked through `scripts/research_potion.sh` or directly with the identical `write_validation_snapshot` sidecar discipline), using `--cede-labels labels/duckdb_native_ceded.txt`, `--distilled-cap 600` (with empty `DOMAIN_CAP_OVERRIDES`), and `minishlab/potion-base-8M` offline.
   - Verify FTMB header dims (`version=5`, `embed=1024`, `stats=27`, `valid=265`), zero EOF truncation, balanced per-label counts (`city`/`region`/`country` near ~900 each, text-to-geography ratio near 1:1), and zero ceded labels in the written records.
2. **Run the 10-epoch proxy drift pre-check** via `scripts/proxy_pretrain.sh` against `output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json` on `output/destination-drift-precheck/drift_precheck_1000.files.txt` with `--config models/m2v8m-259-config.json --cede-labels labels/duckdb_native_ceded.txt`.
3. **Train full seed 42 on Metal** (`m2v8m259bal-s42`) with `models/m2v8m-259-config.json`, `--cede-labels labels/duckdb_native_ceded.txt`, `--epochs 100 --batch-size 32 --lr 0.0001 --weight-decay 0.0001 --dropout 0.35 --seed 42 --head flat --patience 15`, injecting `type_index_keys` (265 keys) and `"value_embed_model": "value_model2vec"` into `config.json`, copying `validation_snapshot.json`, co-locating `value_model2vec` from `models/default/value_model2vec`, and verifying `finetype profile` succeeds on a sample file before snapshotting.
4. **Snapshot full seed 42 drift** on `output/destination-drift-precheck/drift_precheck_1000.files.txt` and run `scripts/drift_report.py` against `output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json`.
5. **Score composed profile path on gold** (`eval/gold/gold_corpus.tsv`, 1,038 columns) via `scripts/score_gold_anchor.py predict` and `score` for both shipped `m2v8m-s43` and `m2v8m259bal-s42` using the exact same `0.6.72` Metal binary.
6. **Diagnose per-class recovery and write the verdict:**
   - Check `city`, `region`, `country`, combined geography mass, and any tripped drift bands on both proxy and full seed.
   - Check gold headline accuracy, wins/losses vs `m2v8m-s43`, and per-class precision/recall for `word`, `entity_name`, `plain_text`, and `alphanumeric_id` (plus whether any of the 15 newly predicted leaves introduce regressions or gains).
   - Commit the proxy and full-seed drift snapshots under `output/destination-drift-precheck/` and fold the full results and go/no-go verdict into `docs/retrain-253-campaign.md` (and update `CLAUDE.md`'s one-line pointer if needed).

## Calls made on the author's behalf

- **259 text-classifiable classes (ceding the 6 DuckDB-native leaves) at `valid_dim = 265`:** The live taxonomy has 265 definitions, of which 6 are DuckDB-native logical types explicitly marked `validation: null` and `generate: on_request` so text training does not ingest synthetic display strings. Ceding those 6 via `labels/duckdb_native_ceded.txt` keeps `valid_dim = 265` aligned with the live binary while excluding non-text labels from the softmax head. Reversible by editing or omitting the cede list.
- **Keep `DOMAIN_CAP_OVERRIDES = {}` as an empty dict:** Preserves symbol compatibility for scripts/tests while eliminating the baked-in geography boost. Reversible.
- **Test uniform `--distilled-cap 600` first without speculative `--type-cap` tuning:** Isolates removing `"geography": 3000` cleanly against the December 9 and December 29 runs, then uses the measured per-class gold breakdown to decide whether a uniform cap raise or targeted `--type-cap` overrides are warranted before launching the three-seed retrain. Reversible.
- **Add optional `--cede-labels` to `scripts/proxy_pretrain.sh` and `scripts/research_potion.sh` (plus `WORKERS` env override):** Keeps both scripts usable on the live 265-definition taxonomy without changing default behaviour when flags are omitted. Reversible.

## Verification

- `python3 scripts/test_prepare_corpus_wiring.py` — passes including new geography cap and `--type-cap` tests.
- `python3 scripts/test_cede_filter.py` — passes including validation of `labels/duckdb_native_ceded.txt`.
- `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace` — green before PR.
- Drift pre-check and full seed 42 snapshots + `scripts/drift_report.py` output recorded and committed.
- Gold composed scoring (`scripts/score_gold_anchor.py`) against shipped `m2v8m-s43` on the same `0.6.72` binary recorded with per-class breakdown (`word`, `entity_name`, `plain_text`, `alphanumeric_id`, geography).
