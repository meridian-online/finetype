# Plan: retrain the default Sense model to the live taxonomy (253 labels)

Spec: `docs/superpowers/specs/2026-12-09-retrain-default-to-live-taxonomy.md`.

Conventions used below:

- `PY` is `eval/gittables/.venv/bin/python`; `BIN` is `./target/release/finetype` built with `--no-default-features --features metal`.
- `DATA` is the standing local checkout that holds the ignored artefacts (corpus `columns.parquet`, the venv, the distilled CSV, shipped weights, the stratified sample list, drift file lists). Task 2 links what the scripts read from `DATA` into this worktree and points what they write at `DATA`, so artefacts outlive the worktree.
- Every `cargo` command holds a build slot; run one at a time and background the long ones.
- Costs are estimates from the M1 Pro record until the pilot replaces them.

## Tasks

### Task 1: `numeric_code` generator stops emitting NAICS codes

Depends on: nothing.

- Write a failing test in `crates/finetype-core` that generates 2,000 `representation.identifier.numeric_code` values across seeds and asserts none is a member of `labels/sets/naics_codes.txt`.
- Replace the NAICS branch in `generator/representation.rs` with department-style codes of the same lengths, and wrap the whole `numeric_code` arm in a redraw loop that rejects any value in the NAICS set, since the ISO, FIPS and product-code branches also hit the set by coincidence. Each branch keeps its share of the draw.
- Show the test fails on the generator as it stands before the change.
- Verify: `cargo test -p finetype-core numeric_code` passes (about 1 min); `cargo run --release -- check` reports all generators passing and 100% alignment (about 2 min).

### Task 2: recipe for 253 labels

Depends on: nothing (parallel with task 1; both land before task 3).

- Add `models/m2v8m-253-config.json` (copy of the 247 config, `valid_dim` and `n_classes` 253; force-added like its siblings).
- `scripts/overnight_potion.sh`: `FTMB` becomes `output/multibranch-training/${TAG}-${EXPECT_VALID}.ftmb` (move the assignment below `EXPECT_VALID`); update the `--help` header to say so and to show the 253 invocation.
- Link the inputs from `DATA` into the worktree and point the output directories (`models/m2v8m253-s*`, `output/multibranch-training`, `output/embed-frontier`, `output/destination-drift-precheck`, `output/paired-disagreement`, `output/retrain-253`) at `DATA`. All are ignored paths; `git status` stays clean. The proxy model that task 4 writes under `models/` is disposable and stays in the worktree; its snapshot and drift report are written to `DATA`.
- Verify: `bash -n scripts/overnight_potion.sh`; `./scripts/overnight_potion.sh --help` shows the new text; `git status --short` lists only the intended files; `$BIN taxonomy | grep -cE '^[a-z]'` prints 253 (about 3 min for the Metal build).

### Task 3: pilot, one seed

Depends on: tasks 1 and 2 committed (the training file records the labels it was built under).

- Run `OVERRIDE_SEEDS=42 ./scripts/overnight_potion.sh --potion <local potion-8M dir> --config models/m2v8m-253-config.json --tag m2v8m253` in tmux session `sense-train-m2v8m253`, sampling GPU utilisation once a minute during training.
- Record: training-file build wall time and record count, per-label counts for the nine new labels and for the previously uncapped distilled label, seed wall time, epochs run, best validation accuracy, GPU utilisation (median and range), s42 gold Sense and composed.
- Check the trained label map: length 253 equals `n_classes`; list live-taxonomy labels absent from it and the reason.
- Decide concurrent or sequential for seeds 43 and 44 by the spec's threshold; if concurrent, add a `PARALLEL_SEEDS=1` path to the script that trains the listed seeds as background jobs and waits, with post-train steps unchanged.
- Verify: `models/m2v8m253-s42/model.safetensors` exists; the script's result file has an s42 row with two numbers, not `ERR`. Cost: unknown, the thing being measured (the M1 Pro record suggests several hours for build plus one seed).

### Task 4: destination-drift pre-check

Depends on: task 3's training file.

- Baseline: `FINETYPE_MODEL=models/m2v8m-s43 $PY scripts/snapshot_sense_distribution.py --label m2v8m-s43-base253 --file-list <the fixed m2v8m file list> --out-dir output/destination-drift-precheck` with the task 2 binary.
- Proxy: `scripts/proxy_pretrain.sh --name m2v8m253-proxy --ftmb output/multibranch-training/m2v8m253-253.ftmb --baseline <baseline json> --config models/m2v8m-253-config.json --file-list <same list>` (the script's model directory prefix stays as it is).
- Confirm the proxy snapshot profiled a non-zero number of columns before reading the gate (an empty snapshot reads as NO-GO).
- Read the drift report by the spec's section 4: the snapshots count composed output, and an upward trip on any label is a NO-GO. On NO-GO: stop, flag the issue for the author with the tripped labels, skip to task 8 with what exists.
- Verify: drift JSON exists; exit code recorded; column count in both snapshots equal. Cost: about 20% of one seed plus two snapshot passes.

### Task 5: seeds 43 and 44, and candidate selection

Depends on: task 4 GO.

- Rerun the script without `OVERRIDE_SEEDS` (seed 42 is skipped as existing), concurrent or sequential per task 3.
- Candidate is the best seed by composed gold, then Sense.
- Verify: result file has three rows of numbers. Cost: two seeds.

### Task 6: post-train readings

Depends on: task 5.

For the candidate and for `m2v8m-s43`, both through one binary with `FINETYPE_MODEL` set:

- Co-locate the value encoder in the candidate directory and set `value_embed_model`, as the shipped model has it; confirm `profile` on a small CSV returns labels under the candidate.
- Sense-distribution snapshot on the same fixed list, then `scripts/drift_report.py <baseline> <candidate>`.
- Gold: `score_gold_anchor.py predict` (composed, and `--raw-model`) then `score`, giving headline, interval and per-type table; list every gold row that flips in either direction.
- Representative band: the same with the representative corpus and `--reframe`.
- External band: `scripts/external_band.py --binary $BIN` under each model.
- Composed passes over the stratified sample for both models: `scripts/gate_candidate_from_cache.py --workdir <dir> --out <model>.parquet` under each `FINETYPE_MODEL` (not the resharpen path, which cannot see a model change).
- Corpus-honest gate: join the oracle into the shipped model's pass as the fast script does, run `scripts/corpus_honest_gate.py`, and record fired bands as a ranked relocation list.
- Verify: each reading has a number for both models from the same binary version; the shipped model's gold headline matches its recorded value for this fixture and binary, or the difference is explained. Cost: about 10 min per composed pass, minutes for the rest.

### Task 7: paired-disagreement gate

Depends on: task 6's two composed passes.

- `make test-paired-gate` first.
- `python3 scripts/paired_disagreement_gate.py run --out-dir output/paired-disagreement/m2v8m253 --baseline <shipped pass> --candidate <candidate pass> --files output/corpus-honest-gate/stratified_sample.files.txt --label m2v8m253`, with `--label-remap` for any retired label found by diffing the two label maps against the live taxonomy.
- Verify: `report.md`, `verdict.json` (stamped advisory) and `spot_check.tsv` exist; no column unanswered. Cost: about 30 headless panel calls, 35 to 60 min.

### Task 8: record, fold and hand off

Depends on: task 7, or an earlier stop.

- Write `docs/retrain-253-campaign.md` per the spec's section 8; add its one-line pointer under the tier-2 references in `CLAUDE.md`; add the 253 invocation where `docs/ARCHITECTURE.md` or `docs/DEVELOPMENT.md` describe training. No local paths, no planning ids.
- Delete this plan and the spec from the branch.
- Full gate before the pull request: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo run --release -- check`, `make test-paired-gate`, `cargo machete`.
- Open the pull request, branch review, checks, links; flag the issue for the author's spot-check with the sheet's location. `work.ready_to_merge` is set only for the recipe pull request; the swap is not part of it.

## Dependency summary

1 and 2 in parallel, then 3, 4, 5, 6, 7, 8 in sequence. Task 4 NO-GO jumps to 8.
