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

## Balanced-cap 259-class pilot (29 December 2026): geography drift fixed, gold still 22 columns short under cap 600

`"geography": 3000` was removed from `DOMAIN_CAP_OVERRIDES` in `scripts/prepare_multibranch_data.py` (leaving `DOMAIN_CAP_OVERRIDES = {}`, covered by unit tests in `scripts/test_prepare_corpus_wiring.py`). On `0.6.72`, the live taxonomy holds 265 labels: 259 text-classifiable leaves plus six DuckDB-native logical-type leaves (`container.array.list`, `container.key_value.map`, `container.object.struct`, `container.object.union`, `container.object.variant`, `geography.format.geometry`) that carry `validation: null` and `generate: on_request` so synthetic display strings do not enter text training. Those six leaves are ceded via `labels/duckdb_native_ceded.txt`, keeping `valid_dim = 265` aligned with the live binary while setting `n_classes = 259` in `models/m2v8m-259-config.json`.

A fresh balanced FTMB (`output/multibranch-training/m2v8m259bal-265.ftmb`) was built with `minishlab/potion-base-8M` offline and uniform `--distilled-cap 600` (67 minutes on 12 workers, 93,511 records in 13,433 table groups, zero extraction errors, zero eval-row-hash leaks; `representation.scientific.inchi` had zero surviving rows after eval-hash deduplication, leaving 258 active classes in the file). Both a 10-epoch proxy (`models/sherlock-m2v8m259bal-proxy-s42`, best epoch 8, val acc 93.12%, 817 s) and a full seed 42 (`models/m2v8m259bal-s42`, best epoch 28, early stop epoch 43, val acc 95.56%, 2,930 s) were trained on Metal and scored on the same `0.6.72` binary. `models/default` was not swapped.

**Verdict: hold the full three-seed retrain at `--distilled-cap 600`.** Removing `"geography": 3000` completely eliminated the geography drift (both proxy and full seed pass **GO** with zero tripped bands) and restored `alphanumeric_id` recall to exact parity with shipped `m2v8m-s43`. However, uniform `--distilled-cap 600` shrinks broad real-world text from 17.03% to 2.95% of the training corpus, leaving gold 22 columns below shipped `m2v8m-s43` (`word` -12, spraying into narrow classes such as `last_name` and `month_name`) and cutting `plain_text + entity_name` emissions by 44% on the 1,000-file sample. Raise the distilled cap for broad real-world classes (keeping `DOMAIN_CAP_OVERRIDES = {}`) and verify one seed before launching three seeds.

### Readings

| Instrument | Shipped `m2v8m-s43` (drift `0.6.69` / gold `0.6.72`) | 244 control `m2v8m244ctrl-s42` | Balanced proxy `m2v8m259bal-proxy` | Balanced seed `m2v8m259bal-s42` |
|---|---:|---:|---:|---:|
| Drift check (26,579 cols): verdict | baseline | **NO-GO** (`region`) | **GO** (0 tripped) | **GO** (0 tripped) |
| Drift check: `geography.location.city` | 221 (0.83%) | 294 (1.11%), 1.33x | 215 (0.81%), 0.97x | 176 (0.66%), 0.80x |
| Drift check: `geography.location.region` | 78 (0.29%) | 252 (0.95%), 3.22x | 26 (0.10%), 0.34x | 57 (0.21%), 0.73x |
| Drift check: `geography.location.country` | 75 (0.28%) | 189 (0.71%), 2.51x | 107 (0.40%), 1.42x | 96 (0.36%), 1.28x |
| Drift check: combined `city + region + country` | 374 (1.41%) | 735 (2.77%), 1.97x | 348 (1.31%), 0.93x | 329 (1.24%), 0.88x |
| Drift check: `plain_text` + `entity_name` | 1,357 + 790 (2,147) | 892 + 470 (1,362) | 369 + 285 (654) | 822 + 391 (1,213) |
| Drift check: `word` | 2,190 (8.24%) | 2,484 (9.35%) | 2,322 (8.74%) | 2,497 (9.39%) |
| Gold corpus, composed (`profile` path, legacy) | 887 / 1,038 = 0.855 (0.832 to 0.875) | 853 / 1,038 = 0.822 (0.797 to 0.844) | not scored | 865 / 1,038 = 0.833 (0.809 to 0.855) |
| Gold corpus, composed (reframe mode) | 891 / 1,038 = 0.858 | not scored | not scored | 871 / 1,038 = 0.839 |

Committed snapshots: `output/destination-drift-precheck/sense_dist_m2v8m259bal_proxy_drift1000.json` and `output/destination-drift-precheck/sense_dist_m2v8m259bal_s42_drift1000.json`.

### Per-class gold and corpus-prior diagnosis

On `eval/gold/gold_corpus.tsv`, `m2v8m259bal-s42` records 17 wins and 39 losses against shipped `m2v8m-s43` (-22 net):

- **Recovered to parity:** `alphanumeric_id` returns to exact parity at 49 of 64 (0.766 recall, 0.875 precision; up from 34 of 64 in the 244 control and 40 of 64 in the 253 pilot). `entity_name` (11 of 17 = 0.647), `integer_number` (156 of 173 = 0.902), `url` (37 of 44 = 0.841), and `decimal_number` (97 of 104 vs 98 of 104) also hold parity. `word`-to-geography losses dropped from 16 (253 pilot) and 13 (244 control) to 3 (`REC_DIR -> country_code`, `name -> city`, `permit_status -> country`).
- **Remaining regression under uniform cap 600:** `word` recall is still 12 columns below shipped (73 of 114 = 0.640 vs 85 of 114 = 0.746; 16 losses, 4 wins). Without the geography override, those losses spray into narrow classes: 4 into `identity.person.last_name` (`checkouttype`, `guardian_relation`, `interaction_type` x2; plus `County` region -> `last_name`), 2 into `datetime.component.month_name` (`status`, `type`), 2 into `alphanumeric_id` (`job_type`, `system`), 3 into geography, and singletons (`gender_code`, `yield`, `rna_sequence`, `plain_text`, `unknown`). `city` also lost 3 gold columns (23 of 26 vs 26 of 26) and `plain_text` lost 2 (19 of 39 vs 21 of 39).
- **Near-band upward movers on the 1,000-file sample:** `container.array.comma_separated` jumped from 4 to 105 (+0.380pp, 23.44x, just 0.020pp below the 0.400pp band floor), `identity.person.last_name` rose from 62 to 143 (+0.305pp, 2.30x), `identity.person.height` rose from 49 to 108 (+0.222pp, 2.19x), and `geography.coordinate.coordinates` rose from 15 to 67 (+0.196pp, 4.35x).
- **Why uniform cap 600 causes this:** comparing exact record counts and corpus shares between pre-repair `m2v8m-244.ftmb` (131,559 records, where `--distilled-cap 600` did not bind on `ordered_distilled`) and balanced `m2v8m259bal-265.ftmb` (93,511 records):

| Label | Shipped `m2v8m-244.ftmb` (share) | Balanced `m2v8m259bal-265.ftmb` (share) | Prior shift |
|---|---:|---:|---:|
| `representation.text.entity_name` | 12,812 (9.74%) | 895 (0.96%) | -90% share |
| `representation.text.plain_text` | 8,004 (6.08%) | 923 (0.99%) | -84% share |
| `representation.text.word` | 1,583 (1.20%) | 941 (1.01%) | -16% share |
| Combined broad text (`entity_name + plain_text + word`) | 22,399 (17.03%) | 2,759 (2.95%) | 5.8x drop |
| Combined geography (`city + region + country`) | 11,726 (8.91%) | 2,739 (2.93%) | 3.0x drop |
| Text-to-geography ratio | 1.91:1 | 1.01:1 | balanced |
| `representation.identifier.alphanumeric_id` | 2,619 (1.99%) | 723 (0.77%) | 2.6x drop |
| `identity.person.last_name` | 531 (0.40%) | 533 (0.57%) | +42% share |
| `container.array.comma_separated` | 422 (0.32%) | 411 (0.44%) | +37% share |

Removing `"geography": 3000` restored the text-to-geography balance (`0.28:1 -> 1.01:1`), which fixed geography drift. Cutting broad text and geography down to 600 distilled rows each compressed real-world text from 17.03% to 2.95% of the corpus while leaving ~200 narrow synthetic classes at ~300 records each, inflating every narrow class's relative prior by ~40% and drawing `word` and `plain_text` columns into `last_name`, `comma_separated`, `month_name`, and `height`.

Emissions of the 15 leaves added since `m2v8m-s43` on `drift_precheck_1000.files.txt`: for the nine leaves present in `0.6.69` (`m2v8m-s43` -> `m2v8m259bal-s42`), `s_expression` 10 -> 34, `timezone_abbreviation` 33 -> 34, `filename` 7 -> 27, `ticker` 0 -> 14, `country_code_alpha3` 0 -> 2, and 0 for `iso_minutes`, `sql_minutes`, `naics`, and `soc`. The six timestamp leaves added in `0.6.70` are absent from the committed `0.6.69` `m2v8m-s43` snapshot and are recovered deterministically by `0.6.72` `datetime_format_refinement` even under a 244-label head; comparing `0.6.72` snapshots (`m2v8m244ctrl-s42` -> `m2v8m259bal-s42`) gives `ctime_tz` 32 -> 32, `ymd_12h` 9 -> 9, `sql_utc` 6 -> 6, `dmy_dash_24h` 6 -> 8, `mdy_12h_seconds` 0 -> 3, and `ctime_offset` 0 -> 0. On gold, one `numeric_code` column (`naic_code`) moved to `identity.industry.naics`.

### Next step before launching three seeds

Keep `DOMAIN_CAP_OVERRIDES = {}` and test one balanced higher-cap pilot on Metal before launching the three-seed retrain: raise `--distilled-cap` uniformly to `2000` (keeping all 1,270 distilled `word` rows and tripling distilled diversity for `city`, `region`, `country`, `integer_number`, `decimal_number`, `full_name`, and `alphanumeric_id`) alongside measured `--type-cap` overrides for `representation.text.entity_name=5000` and `representation.text.plain_text=4000` (giving ~1.6:1 text-to-geography ratio and restoring broad text share toward ~10% of the corpus without letting `isbn` or a single domain dominate). Launch the three-seed 259-class retrain once a single seed clears both the 1,000-file drift gate (`GO`, with `comma_separated` and `last_name` quiet) and composed gold parity (>= 885 of 1,038).

## Higher-cap 259-class pilot (31 December 2026): drift cleanly GO, seed 42 beats sibling `m2v8m-s42` by +20 columns

`scripts/build_ftmb_v5_potion.py` and `scripts/research_potion.sh` now forward `--distilled-cap` and repeatable `--type-cap LABEL=N` to `scripts/prepare_multibranch_data.py` (covered by unit tests in `scripts/test_prepare_corpus_wiring.py`), keeping `DOMAIN_CAP_OVERRIDES = {}` and the default `--distilled-cap 600` intact unless overridden. `scripts/prepare_multibranch_data.py` records `type_cap_overrides` alongside `distilled_cap` in the FTMB manifest, and `scripts/research_potion.sh` verifies requested cap flags against that manifest when reusing an existing FTMB. `scripts/proxy_pretrain.sh` now runs the compiled `./target/release/finetype` binary directly during training (and accepts `--skip-build`) rather than holding a `cargo run` lock for the full training run.

A fresh 259-class FTMB (`output/multibranch-training/m2v8m259cap2k-265.ftmb`) was built offline with `minishlab/potion-base-8M`, `labels/duckdb_native_ceded.txt`, `--distilled-cap 2000`, `--type-cap representation.text.entity_name=5000`, and `--type-cap representation.text.plain_text=4000` (94.0 minutes on 12 workers under concurrent host load, 113,846 records in 15,477 table groups, 7.4 columns/group, 258 active classes because `representation.scientific.inchi` again had zero surviving rows after eval-hash deduplication, zero extraction errors, zero eval-row-hash leaks). Both a 10-epoch proxy (`models/sherlock-m2v8m259cap2k-proxy-s42`, best epoch 9, val acc 90.70%, 1,086.0 s) and full seed 42 (`models/m2v8m259cap2k-s42`, best epoch 44, early stop epoch 59, val acc 92.93%, 5,438.6 s) were trained on Metal and scored on the same `0.6.72` binary. `models/default` was not swapped.

**Verdict: relax the single-seed >= 885 launch gate to a best-of-3 >= 885 promotion gate, and unblock seeds 43 and 44 on the already-built `m2v8m259cap2k-265.ftmb`.** Both the 10-epoch proxy and full seed 42 pass the 1,000-file drift check **GO** with zero tripped bands, geography sits right at shipped levels (396 vs 374, 1.06x), `plain_text + entity_name` recovers 54% over cap 600 (1,213 to 1,873, with `plain_text` at 0.96x of shipped), and the cap-600 upward movers disappear (`comma_separated` 105 to 19, `+0.056pp`; `last_name` 143 to 71, `+0.034pp`). Single seed 42 scores 872 of 1,038 = 0.840 legacy (880 of 1,038 = 0.848 reframe) on `eval/gold/gold_corpus.tsv`, +7 columns over cap 600 (865) but 15 columns below the shipped default `m2v8m-s43` (887) and short of the prior single-seed >= 885 criterion. Scoring all three seeds of the shipped `m2v8m` recipe on the same `0.6.72` binary shows why a single-seed >= 885 bar is tighter than the shipped recipe itself: the shipped recipe has a 37-column seed-to-seed spread (`m2v8m-s42` 852, shipped default `m2v8m-s43` 887, sibling `m2v8m-s44` 889 legacy; 859, 891, 896 reframe; `m2v8m-s43` was selected in June 2026 on Sense accuracy `0.522` vs `s44` `0.493`). Higher-cap seed 42 beats sibling seed `m2v8m-s42` by **+20 columns** (872 vs 852; `word` 76/114 vs 75/114; `alphanumeric_id` 48/64 vs 24/64) and beats shipped default `m2v8m-s43` on macro recall (0.849 vs 0.839 legacy; 0.855 vs 0.844 reframe). Running seeds 43 and 44 on the already-built, drift-verified FTMB tests whether best-of-3 clears >= 885 composed gold parity (alongside post-train drift, paired-disagreement, and corpus-honest gates) without spending another FTMB rebuild first; only if best-of-3 stays below 885 should a further cap or augmentation adjustment be tested.

### Recipe

```sh
# 1. Build the release Metal binary and validation-snapshot helper once.
cargo build --bin finetype -p finetype-cli --no-default-features --features metal --release
cargo build --release -p finetype-build-tools --bin write_validation_snapshot

# 2. Build the 259-class FTMB offline and freeze its validation-rules sidecar
#    so STEP 1 of research_potion.sh can reuse the file without rebuilding.
FTMB="output/multibranch-training/m2v8m259cap2k-265.ftmb"
KEYS_FILE="$FTMB.type_index_keys.json"
SIDECAR="$FTMB.validation_snapshot.json"
echo '["test"]' | ./target/release/finetype extract-features --json --header "test" --validation 2>/dev/null | \
  eval/gittables/.venv/bin/python -c "import json,sys; print(json.dumps(json.load(sys.stdin)['type_index_keys']))" > "$KEYS_FILE"
./target/release/write_validation_snapshot --keys-from "$KEYS_FILE" --out "$SIDECAR"
HF_HUB_OFFLINE=1 TRANSFORMERS_OFFLINE=1 HF_HUB_DISABLE_TELEMETRY=1 \
  eval/gittables/.venv/bin/python scripts/build_ftmb_v5_potion.py \
    --potion minishlab/potion-base-8M \
    --cede-labels labels/duckdb_native_ceded.txt \
    --distilled-cap 2000 \
    --type-cap representation.text.entity_name=5000 \
    --type-cap representation.text.plain_text=4000 \
    --output "$FTMB" \
    --workers 12
./target/release/write_validation_snapshot --keys-from "$KEYS_FILE" --check "$SIDECAR"

# 3. Run the mandatory 10-epoch destination-drift proxy pre-check before training full seeds.
./scripts/proxy_pretrain.sh --name m2v8m259cap2k-proxy \
  --ftmb "$FTMB" \
  --baseline output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json \
  --config models/m2v8m-259-config.json \
  --cede-labels labels/duckdb_native_ceded.txt \
  --file-list output/destination-drift-precheck/drift_precheck_1000.files.txt \
  --skip-build

# 4. Once the proxy returns GO, train the full three seeds (reusing $FTMB and $SIDECAR).
OVERRIDE_SEEDS="42 43 44" ./scripts/research_potion.sh \
  --config models/m2v8m-259-config.json \
  --cede-labels labels/duckdb_native_ceded.txt \
  --distilled-cap 2000 \
  --type-cap representation.text.entity_name=5000 \
  --type-cap representation.text.plain_text=4000 \
  --tag m2v8m259cap2k
```

### Corpus balance

| Label | Shipped `m2v8m-244.ftmb` (131,559) | Cap-600 `m2v8m259bal-265.ftmb` (93,511) | Cap-2000 `m2v8m259cap2k-265.ftmb` (113,846) |
|---|---:|---:|---:|
| `representation.text.entity_name` | 12,812 (9.74%) | 895 (0.96%) | 5,331 (4.68%) |
| `representation.text.plain_text` | 8,004 (6.08%) | 923 (0.99%) | 4,292 (3.77%) |
| `representation.text.word` | 1,583 (1.20%) | 941 (1.01%) | 1,584 (1.39%) |
| Combined broad text (`entity_name + plain_text + word`) | 22,399 (17.03%) | 2,759 (2.95%) | 11,207 (9.84%) |
| Combined geography (`city + region + country`) | 11,726 (8.91%) | 2,739 (2.93%) | 6,922 (6.08%) |
| Text-to-geography ratio | 1.91:1 | 1.01:1 | 1.62:1 |
| `representation.identifier.alphanumeric_id` | 2,619 (1.99%) | 723 (0.77%) | 2,142 (1.88%) |
| `representation.numeric.integer_number` | 4,804 (3.65%) | 892 (0.95%) | 2,331 (2.05%) |
| `representation.numeric.decimal_number` | 2,672 (2.03%) | 912 (0.98%) | 2,382 (2.09%) |
| `identity.person.full_name` | 5,580 (4.24%) | 905 (0.97%) | 2,321 (2.04%) |
| `identity.commerce.isbn` | 1,310 (1.00%) | 898 (0.96%) | 1,308 (1.15%) |
| `identity.person.last_name` | 531 (0.40%) | 533 (0.57%) | 526 (0.46%) |
| `container.array.comma_separated` | 422 (0.32%) | 411 (0.44%) | 426 (0.37%) |

### Readings

| Instrument | Shipped `m2v8m-s43` (drift `0.6.69` / gold `0.6.72`) | Cap-600 `m2v8m259bal-s42` | Cap-2000 proxy `m2v8m259cap2k-proxy` | Cap-2000 seed `m2v8m259cap2k-s42` |
|---|---:|---:|---:|---:|
| Drift check (26,579 cols): verdict | baseline | **GO** (0 tripped) | **GO** (0 tripped) | **GO** (0 tripped) |
| Drift check: `geography.location.city` | 221 (0.83%) | 176 (0.66%), 0.80x | 229 (0.86%), 1.04x | 205 (0.77%), 0.93x |
| Drift check: `geography.location.region` | 78 (0.29%) | 57 (0.21%), 0.73x | 55 (0.21%), 0.71x | 82 (0.31%), 1.05x |
| Drift check: `geography.location.country` | 75 (0.28%) | 96 (0.36%), 1.28x | 74 (0.28%), 0.99x | 109 (0.41%), 1.45x |
| Drift check: combined `city + region + country` | 374 (1.41%) | 329 (1.24%), 0.88x | 358 (1.35%), 0.96x | 396 (1.49%), 1.06x |
| Drift check: `plain_text` + `entity_name` | 1,357 + 790 (2,147) | 822 + 391 (1,213) | 895 + 720 (1,615) | 1,302 + 571 (1,873) |
| Drift check: `word` | 2,190 (8.24%) | 2,497 (9.39%) | 2,233 (8.40%), 1.02x | 2,255 (8.48%), 1.03x |
| Drift check: `container.array.comma_separated` | 4 (0.02%) | 105 (+0.380pp, 23.44x) | 4 (+0.000pp, 1.00x) | 19 (+0.056pp, 4.33x) |
| Drift check: `identity.person.last_name` | 62 (0.23%) | 143 (+0.305pp, 2.30x) | 53 (-0.034pp, 0.86x) | 71 (+0.034pp, 1.14x) |
| Drift check: `representation.identifier.alphanumeric_id` | 524 (1.97%) | 533 (2.01%), 1.02x | 513 (1.93%), 0.98x | 568 (2.14%), 1.08x |
| Gold corpus, composed (`profile` path, legacy) | 887 / 1,038 = 0.855 (0.832 to 0.875) | 865 / 1,038 = 0.833 (0.809 to 0.855) | not scored | 872 / 1,038 = 0.840 (0.817 to 0.861) |
| Gold corpus, composed (reframe mode) | 891 / 1,038 = 0.858 (0.836 to 0.878) | 871 / 1,038 = 0.839 | not scored | 880 / 1,038 = 0.848 (0.825 to 0.868) |

Committed snapshots: `output/destination-drift-precheck/sense_dist_m2v8m259cap2k_proxy_drift1000.json` and `output/destination-drift-precheck/sense_dist_m2v8m259cap2k_s42_drift1000.json`.

### Seed variance and per-class gold breakdown

Scoring all three seeds of the shipped `m2v8m` recipe on the same `0.6.72` binary (with `m2v8m-s43`'s `validation_snapshot.json` paired with sibling seeds `s42` and `s44` from the same `m2v8m-244.ftmb`) establishes the baseline seed-to-seed spread on `eval/gold/gold_corpus.tsv`:

| Model (`0.6.72` binary) | Legacy gold (1,038) | Reframe gold (1,038) | `word` (114) | `plain_text` (39) | `entity_name` (17) | `alphanumeric_id` (64) | `numeric_code` (41) | `city` (26) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Sibling `m2v8m-s42` | 852 (0.821) | 859 (0.828) | 75 (0.658) | 22 (0.564) | 10 (0.588) | 24 (0.375) | 22 (0.537) | 26 (1.000) |
| Shipped default `m2v8m-s43` | 887 (0.855) | 891 (0.858) | 85 (0.746) | 21 (0.538) | 11 (0.647) | 49 (0.766) | 21 (0.512) | 26 (1.000) |
| Sibling `m2v8m-s44` | 889 (0.856) | 896 (0.863) | 83 (0.728) | 20 (0.513) | 9 (0.529) | 51 (0.797) | 21 (0.512) | 26 (1.000) |
| Cap-2000 `m2v8m259cap2k-s42` | 872 (0.840) | 880 (0.848) | 76 (0.667) | 21 (0.538) | 8 (0.471) | 48 (0.750) | 18 (0.439) | 24 (0.923) |

Against shipped `m2v8m-s43` (legacy), `m2v8m259cap2k-s42` records 13 wins and 28 losses (-15 net):

- **Parity or gains:** `plain_text` returns to exact parity at 21 of 39 (0.538, up from 19 of 39 in cap 600), `integer_number` (156 of 173 = 0.902), `url` (37 of 44 = 0.841), `decimal_number` (97 of 104 vs 98 of 104), and `alphanumeric_id` (48 of 64 = 0.750, precision 0.923) hold parity, and `region` (+2, 15 of 16), `state_code` (+1, 7 of 7), `postal_code` (+1, 5 of 5), and `icd10` (+1, 2 of 2) gain over shipped `s43`.
- **Remaining gap vs `m2v8m-s43`:** `word` is -9 net (11 losses, 2 wins; 76 of 114 vs 85 of 114 on `s43`, though ahead of `m2v8m-s42`'s 75 of 114), with no single destination dominating (2 `unknown`, 2 `gender_code`, 2 `country`, 2 `last_name`, and singletons `locale_code`, `color_hsl`, `rna_sequence`; `month_name` losses dropped to zero). `numeric_code` is -3 net (5 losses, 2 wins; one loss is `naic_code` moving to the newly predicted `identity.industry.naics` leaf, two move to `integer_number`, one to `compact_ym`, one to `unix_microseconds`). `entity_name` is -3 net (8 of 17 vs 11 of 17, though precision rose from 0.478 to 0.571, above all three shipped seeds). `city` is -2 (24 of 26 vs 26 of 26 across all three shipped seeds).
- **Remaining minor upward movers on the 1,000-file sample (all well below the 0.400pp band):** `identity.person.height` (49 to 105, `+0.211pp`, 2.13x), `geography.coordinate.coordinates` (15 to 65, `+0.188pp`, 4.23x), `container.array.whitespace_separated` (5 to 45, `+0.150pp`, 8.27x), and `container.array.pipe_separated` (4 to 29, `+0.094pp`, 6.56x).
- **Emissions of the 15 leaves added since `m2v8m-s43` on `drift_precheck_1000.files.txt`:** for the nine `0.6.69` leaves (`m2v8m-s43` -> `m2v8m259cap2k-s42`), `s_expression` 10 -> 24 (down from 34 in cap 600), `timezone_abbreviation` 33 -> 37, `filename` 7 -> 26, `ticker` 0 -> 8 (down from 14 in cap 600), `country_code_alpha3` 0 -> 3, and 0 for `iso_minutes`, `sql_minutes`, `naics`, and `soc`. For the six `0.6.70` timestamp leaves (`m2v8m244ctrl-s42` -> `m2v8m259cap2k-s42`), `ctime_tz` 32 -> 33, `ymd_12h` 9 -> 9, `sql_utc` 6 -> 6, `dmy_dash_24h` 6 -> 8, `mdy_12h_seconds` 0 -> 3, and `ctime_offset` 0 -> 0.

## Higher-cap 259-class three-seed completion (31 December 2026 to 1 January 2027): NO-GO, all three seeds fall 15 to 25 columns below shipped default `m2v8m-s43`

Seeds 43 and 44 were trained on Metal on the same already-built `output/multibranch-training/m2v8m259cap2k-265.ftmb` (`models/m2v8m259cap2k-s43`: best epoch 40 of 55, val acc 92.79%, val loss 0.2705, 15,971.1 s summed epoch time, 290.4 s/epoch mean, 4.44 h; `models/m2v8m259cap2k-s44`: best epoch 47 of 62, val acc 92.79%, val loss 0.2888, 14,892.5 s summed epoch time, 240.2 s/epoch mean, 4.14 h) and scored on the same `0.6.72` binary. Running seeds 43 and 44 concurrently on Metal contended heavily (~350 s/epoch each over epochs 1 to 3 vs ~90 s/epoch for seed 42), so seed 44 was cancelled after epoch 3 and restarted solo after seed 43 finished. `models/default` was not swapped.

**Verdict: NO-GO for promotion on the higher-cap 259-class recipe.** All three seeds fall 15 to 25 columns short of shipped default `m2v8m-s43` on composed gold (`872`, `862`, `869` of 1,038 legacy; best-of-3 is seed 42 at `872`, 13 columns below the `>= 885` parity bar), and seed 44 trips the 1,000-file drift gate (**NO-GO** on `technology.development.version`, 49 to 260, `+0.794pp`, `5.26x`, alongside an aggregate -201 drop in `representation.numeric.decimal_number`, 7,942 to 7,741; `drift_report.py` compares aggregate label counts and does not establish column-level transitions). While all three seeds sit inside the shipped recipe's full 37-column three-seed spread (`m2v8m-s42` 852, `m2v8m-s43` 887, `m2v8m-s44` 889) and beat sibling `m2v8m-s42`, none approaches the selected default `m2v8m-s43` (887) or sibling `m2v8m-s44` (889), and 8 columns that every shipped seed gets right are missed by all three candidate seeds (vs 0 in the reverse direction). Do not run the paired-disagreement or corpus-honest promotion gates on this candidate.

### Three-seed readings

| Instrument | Shipped `m2v8m-s43` (drift `0.6.69` / gold `0.6.72`) | `m2v8m259cap2k-s42` (`0.6.72`) | `m2v8m259cap2k-s43` (`0.6.72`) | `m2v8m259cap2k-s44` (`0.6.72`) |
|---|---:|---:|---:|---:|
| Training best epoch / val acc | 41/56 (91.71%) | 44/59 (92.93%) | 40/55 (92.79%) | 47/62 (92.79%) |
| Drift check (26,579 cols): verdict | baseline | **GO** (0 tripped) | **GO** (0 tripped) | **NO-GO** (`version`) |
| Drift check: `city + region + country` | 374 (1.41%) | 396 (1.49%, 1.06x) | 335 (1.26%, 0.90x) | 365 (1.37%, 0.98x) |
| Drift check: `plain_text` + `entity_name` | 1,357 + 790 (2,147) | 1,302 + 571 (1,873) | 982 + 569 (1,551) | 1,279 + 546 (1,825) |
| Drift check: `word` | 2,190 (8.24%) | 2,255 (8.48%) | 2,715 (10.21%) | 2,439 (9.18%) |
| Drift check: `comma_separated` | 4 (0.02%) | 19 (+0.056pp) | 4 (+0.000pp) | 5 (+0.004pp) |
| Drift check: `last_name` | 62 (0.23%) | 71 (+0.034pp) | 64 (+0.008pp) | 54 (-0.030pp) |
| Drift check: `technology.development.version` | 49 (0.18%) | 41 (-0.030pp, 0.84x) | 19 (-0.113pp, 0.39x) | **260 (+0.794pp, 5.26x)** |
| Gold corpus, composed (legacy, 1,038) | 887 (0.855) | **872 (0.840)** | 862 (0.830) | 869 (0.837) |
| Gold corpus, composed (reframe, 1,038) | 891 (0.858) | **880 (0.848)** | 867 (0.835) | 875 (0.843) |
| Gold macro P / R (legacy) | 0.905 / 0.839 | 0.898 / 0.849 | 0.883 / 0.845 | 0.881 / 0.846 |
| Gold `word` recall (114) | 85 (0.746) | 76 (0.667) | 74 (0.649) | 72 (0.632) |
| Gold `plain_text` recall (39) | 21 (0.538) | 21 (0.538) | 19 (0.487) | 21 (0.538) |
| Gold `entity_name` recall (17) | 11 (0.647) | 8 (0.471) | 10 (0.588) | 9 (0.529) |
| Gold `alphanumeric_id` recall (64) | 49 (0.766) | 48 (0.750) | 44 (0.688) | 50 (0.781) |
| Gold `numeric_code` recall (41) | 21 (0.512) | 18 (0.439) | 18 (0.439) | 18 (0.439) |
| Gold `city` recall (26) | 26 (1.000) | 24 (0.923) | 22 (0.846) | 25 (0.962) |

Committed snapshots: `output/destination-drift-precheck/sense_dist_m2v8m259cap2k_s43_drift1000.json` and `output/destination-drift-precheck/sense_dist_m2v8m259cap2k_s44_drift1000.json`.

### Harness restatement (2 January 2027)

The gold totals and `>= 885` parity bar above were measured before `scripts/score_gold_anchor.py` was fixed to read a single-column `json-schema` property by position rather than header name. Under the old lookup, 10 headerless gold columns whose first cell is a bare number (`column0` under DuckDB's CSV sniffer) recorded a blank on every model. Re-scoring those 10 columns on the same `0.6.72` binary shifts the six models as follows, leaving the **NO-GO** verdict unchanged (all three 259-class seeds remain 15 to 25 columns below shipped default `m2v8m-s43`):

| Model (`0.6.72` binary) | Pre-fix legacy / reframe | Recovered (of 10) | Restated legacy (1,038) | Restated reframe (1,038) |
|---|---:|---:|---:|---:|
| Sibling `m2v8m-s42` | 852 / 859 | +8 | 860 (0.829) | 867 (0.835) |
| Shipped default `m2v8m-s43` | 887 / 891 | +10 | 897 (0.864) | 901 (0.868) |
| Sibling `m2v8m-s44` | 889 / 896 | +9 | 898 (0.865) | 905 (0.872) |
| `m2v8m259cap2k-s42` | 872 / 880 | +10 | 882 (0.850) | 890 (0.857) |
| `m2v8m259cap2k-s43` | 862 / 867 | +10 | 872 (0.840) | 877 (0.845) |
| `m2v8m259cap2k-s44` | 869 / 875 | +9 | 878 (0.846) | 884 (0.852) |

On the two 10-digit epoch-like columns (`3187480517` and `3110054519`, curated as `integer_number`), `m2v8m-s42` predicts `datetime.epoch.unix_seconds` on both and `m2v8m-s44` and `m2v8m259cap2k-s44` predict `datetime.epoch.unix_seconds` on `3110054519`.

**Promotion parity bar on the fixed-harness scale:** the `>= 885` bar cited in the pre-fix sections above was set against the pre-fix shipped baseline (885 on `0.6.69`, 887 on `0.6.72`). Do not compare fixed-harness scores against 885. On the fixed harness, shipped default `m2v8m-s43` scores 897 of 1,038 legacy on `0.6.72`, so the equivalent parity bar is **`>= 895` of 1,038 legacy** (within 2 columns of shipped default `m2v8m-s43`, matching the 2-column margin of `>= 885` against 887). Best-of-3 `m2v8m259cap2k-s42` at 882 remains 13 columns below that bar and 15 columns below `m2v8m-s43`.

### Failure pattern and next diagnostic

- **What stayed fixed across all three seeds:** geography over-emission stays eliminated (`city + region + country` 335 to 396 vs shipped 374), `comma_separated` stays flat (4 to 19 vs 4), `last_name` stays flat (54 to 71 vs 62), and `region` gold recall matches or beats every shipped seed (15 of 16 across all three seeds vs `s42` 15, `s43` 13, `s44` 14).
- **Where all three seeds fall below the shipped recipe:** two per-class recall totals sit below all three shipped seeds (`s42`, `s43`, `s44`): `numeric_code` (`18` of 41 across all three candidate seeds vs `22`, `21`, `21`; one loss is `naic_code` moving to `identity.industry.naics`) and `city` (`24`, `22`, `25` of 26 vs `26` of 26 on every shipped seed). Across all 1,038 columns, 8 columns hit by 3 of 3 shipped seeds are hit by 0 of 3 candidate seeds (`Activecity StringType -> word`, `country_id:id -> unknown`, `certificate_number -> integer_number`, `naic_code -> naics`, `regular_hours -> calver/year`, `Name -> full_name`, `Demo URL -> alphanumeric_id/docker_ref`, `category -> rna_sequence/protein_sequence`), versus 0 columns won by 3 of 3 candidate seeds and missed by all three shipped seeds. Against shipped default `m2v8m-s43` specifically, all three candidate seeds trail by 9 to 13 columns on `word` (`76`, `74`, `72` of 114 vs `s43` 85 and `s44` 83, though adjacent to sibling `s42` at 75) and by 1 to 3 columns on `entity_name` (`8`, `10`, `9` of 17 vs `s43` 11, overlapping siblings `s42` 10 and `s44` 9), with 16 unanimous losses vs 6 unanimous wins against `m2v8m-s43` alone.
- **Next diagnostic (matched augmentation ablation):** isolate `--augmentation-rate 0.35` before tuning caps further. Before the December 8 training-corpus repair, `augment_columns` ran on `blended` and never reached the table-grouped FTMB (`m2v8m-244.ftmb` had 0% effective augmentation); since December 8, each distilled and synthetic source column is selected with 0.35 probability for an in-place augmentation attempt (whitespace, null-mix, case-flip, or mojibake, where encoding and case-variation attempts can leave ASCII-only or numeric columns unchanged) before table sampling, without an A/B check on gold accuracy. Two script prerequisites are required before running a clean ablation: (1) expose and forward `--augmentation-rate` (defaulting to `0.35`) through `scripts/build_ftmb_v5_potion.py` (which currently hardcodes `0.35` in `V19_ARGS`) and `scripts/research_potion.sh`, using a distinct FTMB tag; and (2) isolate augmentation from dataset construction, both by decoupling augmentation into its own seeded RNG in `scripts/prepare_multibranch_data.py` (which currently shares one `rng` with table assembly, distilled grouping, sampling, and shuffling) and by freezing and reusing the same pre-augmentation records and table-group assignments across both builds (or stabilising unordered taxonomy-set iteration in `prepare_multibranch_data.py` and unseeded synthetic generators such as `Uuid::new_v4()` in `crates/finetype-core/src/generator/representation.rs`). Verify identical source-record and table-group identities (differing only in the intended value perturbations), then run a matched seed-42 pair on Metal at `--augmentation-rate 0` vs `0.35` (keeping `--distilled-cap 2000`, `entity_name=5000`, `plain_text=4000`, `DOMAIN_CAP_OVERRIDES = {}`) as an initial screen. Because changing training values shifts training trajectories and the shipped recipe shows a 37-column seed spread (10 columns on this recipe), treat a single seed pair as a screen only and replicate on seeds 43 and 44 for both arms before concluding that augmentation explains the deficit or pivoting to a 244-label slice of the same FTMB.

## Not known

- Whether disabling the newly active value augmentation (`--augmentation-rate 0` vs `0.35` on matched pre-augmentation records and table groups, replicated across seeds 42, 43, and 44) closes the 15-column gold gap to shipped default `m2v8m-s43` while keeping drift **GO**.
- Whether the by-table validation split or the remaining cap/label-count differences (`entity_name` 5,331 vs 12,812, `plain_text` 4,292 vs 8,004, and 15 added synthetic classes) contribute independently if `--augmentation-rate 0` does not recover gold parity.
- The drift figures on a uniform file sample. The committed fixed list (`drift_precheck_1000.files.txt`) is drawn from the stratified sample rather than uniformly across the full corpus.
- Whether the newly predicted taxonomy labels' corpus emissions (notably `s_expression` at 24 columns, `filename` at 26, and `ticker` at 8 on seed 42) are accurate on a spot check.
- How a gold-parity 259-class candidate compares with shipped `m2v8m-s43` on the paired-disagreement gate and the corpus-honest relocation review, neither of which has been run yet.
