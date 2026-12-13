# Retraining the default model to the 253-label taxonomy: stopped at the drift pre-check

Read 9 December 2026, with the `finetype` 0.6.69 binary built from this branch.

The shipped default, `m2v8m-s43`, predicts 244 labels. The taxonomy holds 253, and the nine newer labels reach output only through Sharpen guards. This campaign retrained the same recipe at 253 labels on the repaired training corpus. It stopped after one seed: the retrained model calls a few hundred ordinary text columns countries, and it scores below the shipped model on gold. Nothing was swapped, and seeds 43 and 44 were not trained.

## What a user would see

On 1,000 corpus files (26,579 columns), the shipped model labels 75 columns `geography.location.country`. The retrained seed labels 275. The 212 columns that moved in come from 154 tables, and their headers are not countries: `Type` (31), `quoteSourceName` (25), `imports` (16), `AssignmentStatus`, `sector`, `contentType`. They were `word` (97), `entity_name` (49) and `plain_text` (27) under the shipped model. `region` moved the same way, 78 to 203 columns, under the band.

This is the Precision Principle failing in the direction it exists to prevent: a short text column gains a confident, specific and wrong type.

## Readings

| Instrument | Shipped `m2v8m-s43` | Retrained `m2v8m253-s42` | Result |
|---|---|---|---|
| Drift pre-check, 10-epoch proxy seed, `country` | 75 of 26,579 (0.28%) | 246 (0.93%), 3.26x | NO-GO |
| Post-train drift check, full seed, `country` | 75 (0.28%) | 275 (1.03%), 3.65x | NO-GO |
| Gold corpus, composed (`profile` path) | 885 of 1,037 = 0.853 (0.831 to 0.874) | 859 of 1,037 = 0.828 (0.804 to 0.850) | 26 columns lower |
| Gold corpus, Sense only (training script's scorer) | not re-read | 0.513 | |

The drift band is the calibrated one: a label trips when its share rises by at least 0.40 percentage points and at least 3x. `country` is the only label that tripped on either reading.

On gold the retrained seed wins 21 columns the shipped model misses and loses 47 it gets right. Sixteen of the 47 losses are `word` columns called `country`, `city`, `country_code` or `region`, the same movement the drift check shows.

The nine labels the model newly predicts are the difference between the two label maps: `s_expression`, `timezone_abbreviation`, `iso_minutes`, `sql_minutes`, `ticker`, `country_code_alpha3`, `naics`, `soc` and `filename`. On the 1,000 files, four of them were emitted more often than under the shipped model (`filename` 7 columns to 27, `ticker` 0 to 9, `s_expression` 10 to 43, `country_code_alpha3` 0 to 1), `timezone_abbreviation` barely moved (33 to 34), and `iso_minutes`, `sql_minutes`, `naics` and `soc` were emitted by neither model. None of these were checked for correctness.

Not run, because the campaign stopped: seeds 43 and 44, the representative band, the external-data band, the corpus-honest relocation review and the paired-disagreement gate.

## The pre-check's file list

The pre-check compares two models over one fixed list of 1,000 corpus files. Of the June 2026 uniform list recorded for `m2v8m-s43`, only 127 files remain on disk. Run as originally scripted, the pre-check compared 2,880 columns where the band was calibrated on 13,478, and tripped on `representation.discrete.ordinal` (7 to 27 columns, 10 of them from one table). That reading is not used here.

The readings above come from 1,000 on-disk files drawn from the corpus-honest stratified sample (998 files profiled, 26,579 columns), now committed as corpus-relative paths at `output/destination-drift-precheck/drift_precheck_1000.files.txt` with the shipped baseline at `output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json`. On 13 December 2026 the calibrated band (0.40pp, 3.0x, up) was re-verified on that fixed list across 12 pure model-seed noise controls (all GO) and 5 paid-for drift explosions (all NO-GO); see `output/destination-drift-precheck/calibration.md`.

`scripts/snapshot_sense_distribution.py` resolves relative file-list paths against `--corpus-root` (`$GITTABLES_DIR`, defaulting to `~/datasets/gittables`) and stops when more than a tenth of a fixed list's files are missing (`--allow-missing` overrides), so a thin reading cannot pass as a full one.

## Recipe

```sh
OVERRIDE_SEEDS=42 ./scripts/research_potion.sh --config models/m2v8m-253-config.json --tag m2v8m253
./scripts/proxy_pretrain.sh --name m2v8m253-proxy \
  --ftmb output/multibranch-training/m2v8m253-253.ftmb \
  --baseline output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json \
  --config models/m2v8m-253-config.json \
  --file-list output/destination-drift-precheck/drift_precheck_1000.files.txt
python3 scripts/drift_report.py \
  output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json <candidate snapshot> --json <out>
```

`minishlab/potion-base-8M` must be in the local Hugging Face cache, because the training script forces offline mode.

Changes that landed with the campaign:

- `models/m2v8m-253-config.json`, and `research_potion.sh` names its training file for the config's label count (`research_attractor.sh` follows the same name).
- The `numeric_code` generator no longer emits NAICS codes, which would have been training targets for two labels.
- Seeded weight initialisation works on a Metal device. A seeded training run on Metal stopped at start-up before this.

## Pilot measurements

On an M5 Max with 64 GB:

| Step | Measurement |
|---|---|
| Training-file build | 104 minutes for 99,648 columns in 13,678 table groups |
| One seed | 35 minutes; stopped early at epoch 47, best epoch 32, validation accuracy 95.5% |
| Epoch | about 40 seconds alone, 42 to 52 seconds with a second trainer running |
| GPU | about 5% for the first three minutes, then 100% until training ended |
| 10-epoch proxy | 7 minutes, validation accuracy 93.3% |
| Label map | 253 labels, equal to the live taxonomy |

A second trainer was running for part of the seed (the proxy), which slowed epochs by roughly a fifth. Three seeds at once were not tried.

Training-file columns for the nine newly predicted labels: `filename` 333, `timezone_abbreviation` 329, `naics` 329, `iso_minutes` 325, `country_code_alpha3` 306, `s_expression` 300, `soc` 298, `ticker` 295, `sql_minutes` 286. The distilled cap binds: `isbn` holds 904 columns.

## Rulings

- The target is 253 labels, the live count, not the 251 of the original request.
- The drift pre-check exempts no label. The snapshot counts composed output, so the shipped model already emits the labels Sharpen recovers and a newly predicted label is not exempt for being new. Some still start at zero on a given file list (`ticker` did here); the band applies to those from zero.
- The author ruled on the pre-check NO-GO: follow the fully trained seed's reading on the same files. It tripped on the same label, so the campaign stopped.
- No ceded leaves, and none of the parked training experiments were added to the recipe.

## Not known

- Whether seeds 43 and 44 would over-emit `country` the same way. One seed and its 10-epoch proxy agree; 69 of the full seed's 212 moved columns were also moved by the proxy.
- Why the over-emission appears. The shipped model was trained before the corpus repair (augmentation reaching rows, the distilled cap binding, validation split by table) and at 244 labels. This run changed both at once, so it cannot say which one moved the text and geography boundary.
- The drift figures on a uniform file sample. The committed fixed list (`drift_precheck_1000.files.txt`) is drawn from the stratified sample rather than uniformly across the full corpus.
- Whether the retrained model's predictions of the nine new labels are correct.
- How a retrained model compares with the shipped one on the columns where they disagree. The paired-disagreement gate has still not been run on a real candidate.
