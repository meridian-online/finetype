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

## 244-label control seed (29 December 2026): root cause isolated

The December 9 pilot changed two variables from shipped `m2v8m-s43` at once: the repaired training corpus and the label count (244 to 253). To separate them cleanly, a 244-label control seed (`m2v8m244ctrl-s42`) was trained on Metal with `models/m2v8m-244-config.json` (seed 42) from a direct 244-label slice of the December 9 repaired FTMB (`m2v8m253-253.ftmb`): the 9 added labels were dropped as targets (2,801 records removed, leaving 96,847 records across all 13,678 table groups) and each record's 253-dim validation feature vector and validation snapshot were projected onto the exact 244 `type_index_keys` of `m2v8m-s43`, using `--cede-labels` to deny the 21 labels added since the 244-label taxonomy (live taxonomy on `0.6.72` is 265 labels). Best epoch 21, early stop epoch 36, validation accuracy 95.07%, total time 3,934 s under host load.

**Verdict: the repaired corpus's distilled-cap balance caused the regression, not the 9 added labels.**

| Instrument | Shipped `m2v8m-s43` (`0.6.72`) | 253 pilot `m2v8m253-s42` (`0.6.69`) | 244 control `m2v8m244ctrl-s42` (`0.6.72`) |
|---|---|---|---|
| Drift check (26,579 cols): `geography.location.region` | 78 (0.29%) | 203 (0.76%), 2.60x | 252 (0.95%), 3.22x (**NO-GO**) |
| Drift check: `geography.location.country` | 75 (0.28%) | 275 (1.03%), 3.65x (**NO-GO**) | 189 (0.71%), 2.51x |
| Drift check: `geography.location.city` | 221 (0.83%) | 297 (1.12%), 1.34x | 294 (1.11%), 1.33x |
| Drift check: combined `city + region + country` | 374 (1.41%) | 775 (2.92%), 2.07x | 735 (2.77%), 1.97x |
| Drift check: `plain_text` + `entity_name` | 1,357 + 790 (2,147) | 990 + 392 (1,382) | 892 + 470 (1,362) |
| Gold corpus, composed (`profile` path, legacy mode) | 887 of 1,038 = 0.855 (0.832 to 0.875) | 859 of 1,037 = 0.828 (0.804 to 0.850) | 853 of 1,038 = 0.822 (0.797 to 0.844) |

On the 1,000-file drift check (`output/destination-drift-precheck/sense_dist_m2v8m244ctrl_s42_drift1000.json`), the 244-label control still trips the calibrated band (**NO-GO** on `geography.location.region`, +0.655pp, 3.22x, against both the committed `0.6.69` `sense_dist_m2v8m_s43_drift1000.json` and a fresh `0.6.72` snapshot of `m2v8m-s43`, where `city`, `region` and `country` counts are identical at 221, 78 and 75). Total `city + region + country` mass roughly doubles in both repaired-corpus runs (374 to 775 in the 253 pilot; 374 to 735 in the 244 control) while `plain_text + entity_name` drops by roughly 770 columns in both. Which individual place label crosses 3.0x first (`country` in 253, `region` in 244) is boundary split; the underlying shift is the same geography-over-text surge.

Gold agrees: the 244-label control scores 34 columns below shipped `m2v8m-s43` on the same `0.6.72` binary (15 wins, 49 losses) and reproduces the exact two failure modes of the 253 pilot:

- **Geography absorbing `word`:** 13 of 16 `word` losses move into geography (`5 city`, `4 region`, `2 country_code`, `2 country`; `word` recall drops from 0.746 to 0.614, 70 of 114, identical to the 253 pilot's 70 of 114 and 16 `word`-to-geography losses).
- **`alphanumeric_id` collapsing into `word`:** 15 `alphanumeric_id` columns (mostly `msg_id` in `A_tight_code_vs_alnum`) move to `word`, dropping `alphanumeric_id` recall from 0.766 to 0.531 (34 of 64; the 253 pilot lost 6 the same way, 40 of 64).

### Diagnosis: `DOMAIN_CAP_OVERRIDES` inverted the class prior once `--distilled-cap` bound

Inspecting per-label record counts in `m2v8m-244.ftmb` (pre-repair, 131,559 records) against `m2v8m253-253.ftmb` (repaired, 99,648 records) and `m2v8m244ctrl-244.ftmb` (96,847 records) shows the exact mechanism in `scripts/prepare_multibranch_data.py`:

| Label | Pre-repair `m2v8m-244.ftmb` | Repaired `m2v8m244ctrl-244.ftmb` | Change |
|---|---:|---:|---:|
| `geography.location.region` | 4,799 | 3,319 | -31% (cap 3,000) |
| `geography.location.city` | 3,683 | 3,314 | -10% (cap 3,000) |
| `geography.location.country` | 3,244 | 3,265 | +1% (cap 3,000) |
| `geography.address.full_address` | 1,496 | 1,496 | 0% (cap 3,000) |
| `representation.text.entity_name` | 12,812 | 919 | -93% (cap 600) |
| `representation.text.plain_text` | 8,004 | 906 | -89% (cap 600) |
| `representation.text.word` | 1,583 | 907 | -43% (cap 600) |
| `representation.identifier.alphanumeric_id` | 2,619 | 728 | -72% (cap 600) |
| `identity.person.full_name` | 5,580 | 916 | -84% (cap 600) |
| `representation.numeric.integer_number` | 4,804 | 938 | -80% (cap 600) |
| `representation.numeric.decimal_number` | 2,672 | 947 | -65% (cap 600) |

`DOMAIN_CAP_OVERRIDES = {"geography": 3000}` in `scripts/prepare_multibranch_data.py` was added when `--distilled-cap 600` did not actually bind on `ordered_distilled`. Under the pre-repair bug, uncapped text (`entity_name + plain_text + word` = 22,399) still outnumbered `city + region + country` (11,726) by 1.91 to 1, and `alphanumeric_id` held 2,619 records. Once the December 8 corpus repair made `--distilled-cap 600` bind on the written table groups, every non-geography class fell to roughly 900 records while `region` (3,319), `city` (3,314) and `country` (3,265) stayed at 3.6x every other class (9,898 combined, about 10% of the whole corpus). That flipped the text-to-geography training ratio from 1.91:1 to 0.28:1 (a 6.9x swing in prior odds toward geography) and cut `alphanumeric_id` 3.6x.

### Concrete next fix

1. Remove `"geography": 3000` from `DOMAIN_CAP_OVERRIDES` in `scripts/prepare_multibranch_data.py` so geography shares the same `--distilled-cap` ceiling as text and every other domain.
2. Rebuild one FTMB under the balanced cap and run a 10-epoch proxy drift pre-check plus one full seed (seed 42) on Metal, checking both the 1,000-file drift report (`city + region + country` back near 374, zero band trips) and gold accuracy.
3. On that seed, inspect `alphanumeric_id`, `entity_name`, `plain_text` and `word` recall on gold: if removing the geography boost clears the drift gate while `alphanumeric_id` or broad text classes still under-recall under a uniform cap of 600, raise `--distilled-cap` uniformly (or add measured `--type-cap` overrides for those specific classes) rather than restoring a domain-wide geography boost.

## Not known

- Whether removing `"geography": 3000` alone clears both the drift gate and the `alphanumeric_id` gold drop (728 records under cap 600 vs 2,619 uncapped), or whether the uniform 600 cap, the newly active 35% augmentation, or the by-table validation split also contributes to the `alphanumeric_id -> word` loss.
- The drift figures on a uniform file sample. The committed fixed list (`drift_precheck_1000.files.txt`) is drawn from the stratified sample rather than uniformly across the full corpus.
- Whether a balanced retrain's predictions of the newly added taxonomy labels are correct, and whether the next retrain targets all live taxonomy labels or cedes deterministic / DuckDB-native leaves.
- How a balanced retrained model compares with the shipped one on the columns where they disagree. The paired-disagreement gate has still not been run on a real candidate.
