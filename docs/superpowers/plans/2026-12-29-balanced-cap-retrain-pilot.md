# Balanced Cap Retrain Pilot Implementation Plan

Spec: `docs/superpowers/specs/2026-12-29-balanced-cap-retrain-pilot.md`

## Task Dependency Graph

- Task 1 (remove geography cap override + tests) -> independent
- Task 2 (add 259-class config, DuckDB-native cede list, and script `--cede-labels` wiring) -> independent of Task 1
- Task 3 (build balanced FTMB and run 10-epoch proxy drift pre-check) -> depends on Task 1 and Task 2
- Task 4 (train full seed 42 on Metal and run post-train drift + gold evaluation) -> depends on Task 3
- Task 5 (record verdict in `docs/retrain-253-campaign.md`, commit snapshots, fold/delete spec and plan, run full gate) -> depends on Task 4

## Tasks

### Task 1: Remove `"geography": 3000` from `DOMAIN_CAP_OVERRIDES` and add cap tests

Files:
- Modify `scripts/prepare_multibranch_data.py`
- Modify `scripts/test_prepare_corpus_wiring.py`

Steps:
1. Empty `DOMAIN_CAP_OVERRIDES = {}` in `scripts/prepare_multibranch_data.py`, updating the comment to note that domain-wide geography overrides were removed so geography shares `--distilled-cap` with every other domain and per-build overrides belong on `--type-cap LABEL=N`.
2. Add tests in `scripts/test_prepare_corpus_wiring.py`:
   - `test_geography_obeys_distilled_cap`: pass >cap columns for `geography.location.city`, `geography.location.region`, and `geography.location.country` with `--distilled-cap 3` and assert each is capped at 3 in `got["ordered"]`.
   - `test_type_cap_overrides_single_label`: pass `--distilled-cap 3 --type-cap representation.text.word=5` (resetting `pmd.TYPE_CAP_OVERRIDES` in a `finally` block) and assert `word` keeps 5 while a sibling/other label stays capped at 3.

Verification:
- Command: `python3 scripts/test_prepare_corpus_wiring.py`
- Expected: all tests pass (`9/9 passed`, exit 0).

### Task 2: Add DuckDB-native cede list, 259-class model config, and `--cede-labels` script flags

Files:
- Create `labels/duckdb_native_ceded.txt`
- Create `models/m2v8m-259-config.json`
- Modify `scripts/test_cede_filter.py`
- Modify `scripts/proxy_pretrain.sh`
- Modify `scripts/research_potion.sh`

Steps:
1. Create `labels/duckdb_native_ceded.txt` listing the 6 DuckDB-native logical-type leaves (`container.array.list`, `container.key_value.map`, `container.object.struct`, `container.object.union`, `container.object.variant`, `geography.format.geometry`) with a short header comment matching `labels/ceded_leaves.txt` conventions.
2. Create `models/m2v8m-259-config.json` matching `models/m2v8m-253-config.json` with `valid_dim: 265` and `n_classes: 259`.
3. Extend `scripts/test_cede_filter.py` to also validate `labels/duckdb_native_ceded.txt` against the shipped taxonomy (exists, 6 unique valid taxonomy keys, all marked `validation: null` / `generate: on_request`).
4. Add optional `--cede-labels PATH` to `scripts/proxy_pretrain.sh` (forwarded to `train-multi-branch`) and `scripts/research_potion.sh` (forwarded to both `build_ftmb_v5_potion.py` and `train-multi-branch`), plus `WORKERS="${WORKERS:-8}"` in `scripts/research_potion.sh`.

Verification:
- Commands: `python3 scripts/test_cede_filter.py && bash -n scripts/proxy_pretrain.sh && bash -n scripts/research_potion.sh`
- Expected: all tests pass and both shell scripts parse cleanly (exit 0).

### Task 3: Build the balanced 259-class FTMB and run the 10-epoch proxy drift pre-check

Files / artefacts:
- Build Metal release binary (`./target/release/finetype` and `./target/release/predict_multibranch`)
- Build balanced FTMB (`m2v8m259bal-265.ftmb` + `.validation_snapshot.json` + `.type_index_keys.json`, persisted to standing checkout `output/multibranch-training/`)
- Run `scripts/proxy_pretrain.sh` producing `output/destination-drift-precheck/sense_dist_m2v8m259bal_proxy_drift1000.json` and `output/destination-drift-precheck/proxy_drift_m2v8m259bal-proxy.json`

Steps:
1. Ensure worktree has read access to gitignored inputs (`output/distillation-v3/sherlock_distilled.csv.gz`, `models/model2vec/`, `models/m2v8m-s43/`, `eval/gittables/.venv`, `eval/gittables/corpus_pass/columns.parquet`) without tracking any symlinks in git. Note: `output/distillation-v4/` has no CSVs on disk, matching both shipped `m2v8m-244` and December 9 `m2v8m253` (both built with `distilled: 0` for `user_agent` and `loinc`), so keeping `output/distillation-v4/` empty preserves the single-variable comparison.
2. Build release Metal binaries (`finetype`, `predict_multibranch`).
3. Freeze `type_index_keys` (265 keys) and `validation_snapshot.json`, then run `build_ftmb_v5_potion.py` with `--potion minishlab/potion-base-8M --cede-labels labels/duckdb_native_ceded.txt --workers 12` to build `m2v8m259bal-265.ftmb`.
4. Verify FTMB header (`v5`, `embed=1024`, `stats=27`, `valid=265`), zero EOF truncation, zero ceded records, and inspect per-label record counts (`city`, `region`, `country`, `entity_name`, `plain_text`, `word`, `alphanumeric_id`, total records/groups).
5. Run `scripts/proxy_pretrain.sh --name m2v8m259bal-proxy --ftmb ... --baseline output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json --config models/m2v8m-259-config.json --cede-labels labels/duckdb_native_ceded.txt --file-list output/destination-drift-precheck/drift_precheck_1000.files.txt`.
6. Copy the resulting proxy snapshot to `output/destination-drift-precheck/sense_dist_m2v8m259bal_proxy_drift1000.json` (and copy the FTMB/sidecars to the standing checkout so they survive worktree cleanup).

Verification:
- Command: `python3 scripts/drift_report.py output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json output/destination-drift-precheck/sense_dist_m2v8m259bal_proxy_drift1000.json`
- Expected: drift report prints full table and GO/NO-GO verdict on 26,579 columns (`998/1,000` files profiled).
- Estimated cost: ~60-90 min FTMB build (CPU, 12 workers) + ~7 min proxy train (Metal) + ~2 min snapshot.

### Task 4: Train full seed 42 on Metal and evaluate drift + composed gold accuracy

Files / artefacts:
- Train `models/m2v8m259bal-s42` on Metal (persisted to standing checkout `models/m2v8m259bal-s42`)
- Snapshot `output/destination-drift-precheck/sense_dist_m2v8m259bal_s42_drift1000.json`
- Score composed profile path on `eval/gold/gold_corpus.tsv` for shipped `m2v8m-s43` and `m2v8m259bal-s42`

Steps:
1. Train seed 42 on Metal via `./target/release/finetype train-multi-branch --data ... --output ... --model-config models/m2v8m-259-config.json --cede-labels labels/duckdb_native_ceded.txt --epochs 100 --batch-size 32 --lr 0.0001 --weight-decay 0.0001 --dropout 0.35 --seed 42 --head flat --patience 15`.
2. Inject `type_index_keys` (265 keys) and `"value_embed_model": "value_model2vec"` into `config.json`, copy `validation_snapshot.json` (checked via `write_validation_snapshot --check-keys`), co-locate `value_model2vec` from `models/m2v8m-s43/value_model2vec`, and smoke-test `FINETYPE_MODEL=... ./target/release/finetype profile` on a sample CSV to confirm the dual encoder loads cleanly before running the drift snapshot and gold predictions.
3. Snapshot `m2v8m259bal-s42` on `output/destination-drift-precheck/drift_precheck_1000.files.txt` (`sense_dist_m2v8m259bal_s42_drift1000.json`) and run `scripts/drift_report.py` against `sense_dist_m2v8m_s43_drift1000.json`.
4. Run `scripts/score_gold_anchor.py predict` and `score` on `eval/gold/gold_corpus.tsv` with the `0.6.72` Metal binary for both `models/m2v8m-s43` and `models/m2v8m259bal-s42`.
5. Run a per-class diagnostic script comparing `m2v8m-s43` vs `m2v8m259bal-s42` on gold: headline accuracy, Wilson CI, wins/losses, per-class precision/recall for `word`, `entity_name`, `plain_text`, `alphanumeric_id`, `city`, `region`, `country`, and emissions/hits for the 15 newly predicted labels.

Verification:
- Commands:
  - `python3 scripts/drift_report.py output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json output/destination-drift-precheck/sense_dist_m2v8m259bal_s42_drift1000.json`
  - `eval/gittables/.venv/bin/python scripts/score_gold_anchor.py score --gold eval/gold/gold_corpus.tsv --predictions ... --model-name m2v8m259bal-s42 --out-dir ...`
- Expected: complete drift report and composed gold score on all 1,038 gold columns, plus exact per-class breakdown.
- Estimated cost: ~35 min Metal training + ~5 min drift & gold evaluation.

### Task 5: Record results and verdict, fold docs, remove spec/plan, and run full gate

Files:
- Commit `output/destination-drift-precheck/sense_dist_m2v8m259bal_proxy_drift1000.json`
- Commit `output/destination-drift-precheck/sense_dist_m2v8m259bal_s42_drift1000.json`
- Modify `docs/retrain-253-campaign.md`
- Modify `CLAUDE.md` (update one-line summary for `docs/retrain-253-campaign.md`)
- Delete `docs/superpowers/specs/2026-12-29-balanced-cap-retrain-pilot.md` and `docs/superpowers/plans/2026-12-29-balanced-cap-retrain-pilot.md`

Steps:
1. Update `docs/retrain-253-campaign.md` with the balanced-cap pilot section: FTMB record counts and text-to-geography ratio, 10-epoch proxy and full seed 42 drift readings, composed gold score vs shipped `m2v8m-s43`, per-class analysis of geography, `alphanumeric_id`, and broad text classes, rulings made during the pilot (including ceding the 6 DuckDB-native leaves), and the explicit verdict on launching the full three-seed retrain (or exact cap adjustments needed first).
2. Update the one-line pointer to `docs/retrain-253-campaign.md` in `CLAUDE.md`.
3. Remove the temporary spec and plan files under `docs/superpowers/` now that their findings and rulings are folded into `docs/retrain-253-campaign.md`.
4. Ensure no untracked gitignored symlinks remain dirty, and verify `models/default` is untouched (`models/default -> m2v8m-s43`).
5. Run the full verification gate:
   - `python3 scripts/test_prepare_corpus_wiring.py`
   - `python3 scripts/test_cede_filter.py`
   - `cargo fmt --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`

Verification:
- All Python tests, `cargo fmt --check`, `cargo clippy`, and `cargo test` exit 0.
- `git diff origin/main -- models/default` is empty.
