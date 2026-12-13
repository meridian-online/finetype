# Destination-drift pre-check: band calibration

The drift gate must trip on paid-for destination-drift explosions and stay quiet on pure model-seed noise. The calibrated band, and the `scripts/drift_report.py` defaults, remain:

| knob | value | what it suppresses |
|---|---:|---|
| `--abs-floor` | 0.0040 (0.40pp) | small-base labels whose raw counts wobble |
| `--rel-mult` | 3.0x | large stable labels that drift a few columns |
| `--direction` | up | shrinking labels (a cluster shedding false positives or a benign reshuffle) |

## Current calibration on `drift_precheck_1000.files.txt` (13 December 2026)

Only 127 of the 1,000 files named in the original June 2026 uniform list remain on disk; the local corpus checkout holds the corpus-honest stratified sample (`output/corpus-honest-gate/stratified_sample.files.txt`). `output/destination-drift-precheck/drift_precheck_1000.files.txt` fixes 1,000 on-disk files from that sample as corpus-relative paths (resolved against `$GITTABLES_DIR`, defaulting to `~/datasets/gittables`).

All readings below were taken with the `finetype` 0.6.69 composed `profile` binary on that single fixed list (998 of 1,000 files profiled, 26,579 columns, zero missing files on disk). The shipped baseline snapshot is `output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json`.

### Verdicts

| pair | meaning | verdict | binding label |
|---|---|---|---|
| `m2v8m-s43` -> `m2v8m-s42` | pure seed noise (shipped dual-encoder family) | **GO** | none |
| `m2v8m-s43` -> `m2v8m-s44` | pure seed noise (shipped dual-encoder family) | **GO** | none |
| all 4 other `m2v8m` directed seed pairs | pure seed noise (`s42`/`s43`/`s44`) | **GO** | none |
| all 6 `m2v-244` directed seed pairs | pure seed noise (`s42`/`s43`/`s44`) | **GO** | none |
| `m2v8m-s43` -> `m2v8m253-s42` | paid-for 253-label `country` over-emission (full seed) | **NO-GO** | `geography.location.country` +0.75pp, 3.65x |
| `m2v8m-s43` -> `sherlock-m2v8m253-proxy-s42` | paid-for 253-label `country` over-emission (10-epoch proxy) | **NO-GO** | `geography.location.country` +0.64pp, 3.26x |
| `v19-s42` -> `v22-s44` | paid-for geography over-emission | **NO-GO** | `geography.location.city` +1.55pp, 3.34x |
| `v19-s42` -> `v27-proxy` | paid-for categorical explosion | **NO-GO** | `representation.discrete.categorical` +8.04pp, 23.86x |
| `v19-s42` -> `mfg-localefmt-proxy` | paid-for `json_array` explosion | **NO-GO** | `container.object.json_array` +0.47pp, 4.14x |

All 12 pure seed-noise control pairs pass GO with no false alarms, and all 5 unmitigated destination-drift explosions trip NO-GO on their known signature labels, including both the 10-epoch proxy and the full seed of the 253-label retrain.

### Margins

- **Relative axis (among labels rising by at least 0.40pp).** Worst noise mover across all 6 `m2v8m` seed pairs is `representation.text.plain_text` at 1.13x (+0.59pp, `s44` -> `s42`); across all 6 `m2v-244` seed pairs it is `representation.text.plain_text` at 1.59x (+2.15pp, `s42` -> `s44`). Smallest true NO-GO signal is the 10-epoch proxy `m2v8m253-proxy` `geography.location.country` at 3.26x (full seed `m2v8m253-s42` is 3.65x; `v22-s44` `city` is 3.34x). The 3.0x gate sits in the (1.59x, 3.26x) gap with 1.41x headroom above the worst noise mover (1.87x above `m2v8m` noise) and 0.26x below the 10-epoch proxy (0.65x below the full seed).
- **Absolute axis (among labels rising by at least 3.0x).** Worst noise mover across all 6 `m2v8m` seed pairs is `geography.address.street_suffix` at +0.18pp (6.65x, `s43` -> `s42`); across all 6 `m2v-244` seed pairs it is `representation.discrete.ordinal` at +0.29pp (10.18x, `s44` -> `s43`). Smallest true NO-GO signal is `mfg-localefmt-proxy` `container.object.json_array` at +0.47pp (4.14x); smallest `m2v8m`-family signal is `m2v8m253-proxy` `country` at +0.64pp (full seed +0.75pp). The 0.40pp floor sits in the (+0.29pp, +0.47pp) gap with 0.11pp headroom above the worst noise mover (0.22pp above `m2v8m` noise) and 0.07pp below the smallest NO-GO (0.24pp below `m2v8m253-proxy`).
- **Direction.** Shrinking labels remain structurally excluded by `--direction up`.

### Scope limits

- `drift_precheck_1000.files.txt` is drawn from the corpus-honest stratified sample, which favours files containing rare labels (26.6 columns per file against 13.5 on the June 2026 uniform draw). The band is verified on this list, not re-verified on a uniform draw from the full corpus.
- Two historical NO-GO models on disk (`attneg2-s44` and `sherlock-mfg-coords-proxy-s42`) now pass GO under the 0.6.69 composed binary because Sharpen guards shipped after those runs veto their false positives (`geography.format.wkt` and `datetime.epoch.unix_seconds`). That reflects composed-pipeline protection rather than list insensitivity.

### Reproduce

```sh
python3 scripts/drift_report.py \
  output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json \
  output/destination-drift-precheck/sense_dist_m2v8m_s42_drift1000.json  # GO (exit 0)
python3 scripts/drift_report.py \
  output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json \
  output/destination-drift-precheck/sense_dist_m2v8m_s44_drift1000.json  # GO (exit 0)
python3 scripts/drift_report.py \
  output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json \
  output/destination-drift-precheck/sense_dist_m2v8m253_proxy_drift1000.json  # NO-GO (exit 1)
python3 scripts/drift_report.py \
  output/destination-drift-precheck/sense_dist_m2v8m_s43_drift1000.json \
  output/destination-drift-precheck/sense_dist_m2v8m253_s42_drift1000.json    # NO-GO (exit 1)
python3 scripts/drift_report.py \
  output/destination-drift-precheck/sense_dist_v19_s42_drift1000.json \
  output/destination-drift-precheck/sense_dist_v22_s44_drift1000.json         # NO-GO (exit 1)
python3 scripts/drift_report.py \
  output/destination-drift-precheck/sense_dist_v19_s42_drift1000.json \
  output/destination-drift-precheck/sense_dist_v27_proxy_drift1000.json       # NO-GO (exit 1)
python3 scripts/drift_report.py \
  output/destination-drift-precheck/sense_dist_v19_s42_drift1000.json \
  output/destination-drift-precheck/sense_dist_mfg_localefmt_proxy_drift1000.json  # NO-GO (exit 1)
```

To re-take the shipped baseline snapshot on the fixed list:

```sh
FINETYPE_MODEL=models/default \
  python3 scripts/snapshot_sense_distribution.py \
  --label m2v8m_s43_drift1000 \
  --file-list output/destination-drift-precheck/drift_precheck_1000.files.txt \
  --out-dir output/destination-drift-precheck
```

---

## Historical calibration on the June 2026 uniform 1,000-file list

All evidence below came from the original fixed 1,000-file / 13,533-column uniform corpus sample (`sense_dist_v19fx_s42.files.txt`, identical file list across every snapshot; DuckDB reservoir sampling is not seed-reproducible, so a shared list is mandatory or the diff conflates corpus churn with the model change). Most of those files are no longer on disk locally; the recorded snapshots remain in this directory so the historical verdicts stay reproducible.

| pair | meaning | verdict | binding label |
|---|---|---|---|
| v22 -> v23 | paid-for categorical explosion | **NO-GO** | `representation.discrete.categorical` +6.13pp, 4.10x |
| v19 -> v24 | paid-for untargeted-boundary explosion | **NO-GO** | `geography.coordinate.latitude` +0.64pp, 5.65x |
| v19 s42 -> s43 | pure model-seed noise (same files) | **GO** | none |

The v24 row is the one the hand-picked `watch` block missed: latitude was never pre-registered, yet the full-label-space report flags it. That is why this instrument supersedes the watch block.

### Historical margins

- **Relative axis.** Worst noise mover was `technology.internet.user_agent` at 2.23x; smallest true signal was v23 categorical at 4.10x. 3.0x sat near-centrally in that (2.23x, 4.10x) gap: 0.77x headroom below, 1.10x above.
- **Absolute axis.** The floor excluded small-base wobblers that cleared the relative line (`identity.commerce.isbn` moved +0.32pp at 4.19x and was excluded only by the 0.40pp floor). The smallest true signal it had to pass was v24 latitude at +0.64pp (0.24pp headroom, against 0.08pp to isbn below).
- **Direction.** The control's `container.array.comma_separated` collapsed -2.93pp; v23 and v24 shrank many labels. All were excluded structurally by `--direction up`.

### Reproduce (historical snapshots)

```sh
cd output/destination-drift-precheck
python3 ../../scripts/drift_report.py sense_dist_v19fx_s42.json sense_dist_v19fx_s43.json  # GO  (exit 0)
python3 ../../scripts/drift_report.py sense_dist_v22fx.json     sense_dist_v23fx.json      # NO-GO (exit 1)
python3 ../../scripts/drift_report.py sense_dist_v19fx_s42.json sense_dist_v24fx.json      # NO-GO (exit 1)
```

Structured historical reports: `drift_{control,v23,v24}.json`. Exit code is the gate (0 GO, 1 NO-GO), so a launcher gates on it directly.
