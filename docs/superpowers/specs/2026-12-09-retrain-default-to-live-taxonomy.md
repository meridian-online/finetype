# Retrain the default Sense model to the live taxonomy (253 labels)

Date: 2026-12-09. Status: spec, written with the author away.

## Problem

The shipped default, `m2v8m-s43`, predicts 244 labels. The taxonomy defines 253 (`labels/definitions_*.yaml`, counted 2026-12-09: container 12, datetime 89, finance 29, geography 26, identity 35, representation 32, technology 30). `CLAUDE.md` requires the default to be reproducible from a committed recipe and to predict the live taxonomy. Nine types reach output today only where a Sharpen rule recovers them.

The issue was filed at 251 labels. Two types were added since, so the target is the live count at the moment the training file is built, which is 253 today.

## Goals

1. A committed recipe that builds a 253-label training file with the repaired data pipeline and trains three seeds of the potion-8M dual-encoder model from it.
2. A measurement of training on the M5 Max: wall time for one seed on Metal, and whether one seed keeps the GPU busy.
3. A candidate judged by every instrument in the promotion order that can run without the author, with each reading recorded in a tracked document.
4. A paired-disagreement gate run of the candidate against `m2v8m-s43`, both as composed passes from one binary over the corpus-honest stratified sample, ending in a spot-check sheet for the author.

## Non-goals

- Swapping `models/default`, publishing weights, or cutting a release. The swap waits on the author's pass over the spot-check sheet.
- Any architecture change: no encoder swap, no head change, no branch removal, no label-space reduction (`--cede-labels` stays off). This is the shipped recipe at a wider label space on a repaired corpus.
- New training data sources, hard-negative additions or new Sharpen rules.
- Renaming "overnight" scripts to "research run" (a separate, lower-priority tidy-up).
- Making the corpus-honest gate return GO for a retrain. For a model swap its bands are a ranked relocation list to review, not a verdict.

## What is being varied

Against the run that produced `m2v8m-s43`, three things differ, and they cannot be separated in one run:

- **Label space**: 244 to 253. The nine new labels have generator data only; the distilled corpus labels predate them.
- **Repaired pipeline**: augmentation now reaches training rows, the distilled cap binds (one label held 12,812 distilled records against a nominal 600), decontamination and the leakage filter act on the table-grouped build, and the validation split is grouped by table.
- **Generator fix**: `representation.identifier.numeric_code` stops emitting NAICS codes (below).

This is accepted. The paired gate and gold compare the candidate with the shipped model as a whole, which is the question a swap asks.

## Design

### 1. Prerequisite: the numeric-code generator stops emitting NAICS codes

`crates/finetype-core/src/generator/representation.rs` gives `numeric_code` a branch of 94 NAICS codes, about a quarter of that label's generated values. With `identity.industry.naics` in the model's label space, the same values would be training targets for two labels. The branch is replaced with department-style codes of the same lengths. The other three branches (ISO numeric country codes, county FIPS codes, four-digit product codes) also produce NAICS members by coincidence, so the whole generator draws again whenever its value is in the NAICS set; each branch keeps its share of the draw. A test fails if a generated `numeric_code` value is in `labels/sets/naics_codes.txt`. The cost is that the few ISO country codes that are also NAICS codes (324, 484, 524 and others) leave this label's generated data. This lands before the training file is built.

### 2. Recipe

- `models/m2v8m-253-config.json`: a copy of `models/m2v8m-247-config.json` with `valid_dim` and `n_classes` set to 253.
- `scripts/overnight_potion.sh`: the training file name takes the config's `valid_dim` in place of the literal `244`, so a 253-label build cannot reuse or overwrite a 244-label file. The 244 path is unchanged for a 244 config.
- Run tag `m2v8m253`; candidates are `models/m2v8m253-s42`, `-s43`, `-s44`.
- The value encoder is read from a local potion-8M directory, since the script forces Hugging Face offline.
- The label map the trainer writes is checked: its length equals `n_classes`, and the labels it lacks from the live taxonomy are listed and explained (the internal categorical sentinel is expected to be absent).

### 3. Pilot (one seed)

`OVERRIDE_SEEDS=42` through the full script. Recorded: wall time of the training-file build, wall time of the seed, epochs run, GPU utilisation sampled during training. If GPU utilisation of one seed is low enough that three concurrent seeds would fit (sustained under about 40%), the script gains a concurrent-seeds option and seeds 43 and 44 train together; otherwise they train in sequence as now. The pilot's model is kept as seed 42.

### 4. Destination-drift pre-check

`scripts/proxy_pretrain.sh` with the 253 config, one seed, 10 epochs, on the 253 training file. The baseline snapshot is `m2v8m-s43` profiled by the same binary over one fixed file list. The gate is `scripts/drift_report.py` at its calibrated band.

A NO-GO stops the campaign before seeds 43 and 44 train. The report, with the labels that tripped the band, goes to the author.

The snapshot counts the label `profile` emits, which is the composed output after Sharpen, not the raw model's choice. The shipped model's baseline therefore already counts the columns Sharpen recovers to the nine new labels, and they are not at zero. So no label is exempt: an upward trip on any label, new or existing, is a NO-GO.

### 5. Three-seed train and scoring

Seeds 43 and 44 train. The script scores each seed on gold (Sense and composed). The best seed by composed gold, then Sense, is the candidate.

### 6. Post-train readings on the candidate

All through the `profile` path with `FINETYPE_MODEL` set, from one binary, against `m2v8m-s43` re-scored by the same binary:

| Instrument | Role | Bar |
|---|---|---|
| Post-train label-distribution check (composed output, the check `CLAUDE.md` calls the Sense-distribution check) | mandatory | drift report against the same baseline; trips are listed and explained |
| Gold corpus, composed and Sense, with rare-type scoreboard | blocking for a swap | candidate holds gold within the confidence interval |
| Representative band | advisory | candidate-vs-shipped delta |
| External-data band | advisory | candidate-vs-shipped delta |
| Paired-disagreement gate | advisory, author spot-check required | win rate with 95% interval |
| Corpus-honest gate | relocation review for a model swap | fired bands listed as ranked relocations |

A candidate that drops gold beyond the interval is reported as failed; the remaining readings still run so the failure is described, and the paired gate still runs because it is the second half of the gate's own acceptance.

### 7. Paired-disagreement gate

`scripts/paired_disagreement_gate.py run` with the shipped model's composed pass and the candidate's composed pass over `stratified_sample.files.txt`, both produced now by one binary. `--label-remap` is passed for any label present in one model's label map and retired from the taxonomy. Default panel and sample size. Output: `report.md`, `verdict.json`, `spot_check.tsv`.

### 8. Record

`docs/retrain-253-campaign.md` holds the recipe commands, the pilot measurements, each gate's reading with the date and binary version, and what is not known. Gate outputs that name local dataset paths stay out of git. `CLAUDE.md`'s project state is not changed to name a new default, because no swap happens here.

## Calls made on the author's behalf

Each is reversible and leaves the swap decision untouched.

1. **Target is 253, not 251.** The issue's intent is the live taxonomy; the count moved after filing.
2. **The NAICS generator fix is in this branch.** The author's planning comment lists it as bearing on this retrain directly, and it must precede the training-file build.
3. **The other parked experiments stay out** (tail-covering eval, conditional softmax, per-column embed arbitration, sibling context, value-overlap stratification), as the same comment says.
4. **No ceded leaves.** An earlier label-space reduction lost composed accuracy on all three seeds.
5. **The drift pre-check exempts no label**, new or existing (section 4).
6. **Seeds train concurrently only if the pilot shows idle GPU**, at the threshold in section 3.
7. **A gold failure does not stop the paired gate**, for the reason in section 6.
8. **Artefacts outlive the worktree.** The three seed models, the training file and gate outputs are written to the standing local checkout's ignored paths, so they remain after this branch merges. The 10-epoch proxy model is disposable; only its snapshot and drift report are kept.

## Stop

After the paired-disagreement gate reports, the work stops and the issue is flagged for the author's spot-check. Nothing is swapped.

## Not known until the run

- Whether a retrain on the repaired corpus holds composed gold. Six earlier retrains ran through the defective pipeline, so their record does not predict this one.
- Whether the capped distilled label, now 600 records in place of 12,812, moves that label's recall.
- Whether nine generator-only labels are learned well enough to matter, given Sharpen already recovers them.
- Wall time on this machine.
