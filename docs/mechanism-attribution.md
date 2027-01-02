# Mechanism Attribution: Reading the Validate-Corpus Report

When `make validate-corpus` runs, it round-trips every dataset in `eval/datasets/validate_manifest.csv` through FineType (`profile` -> JSON Schema -> `validate`). Any dataset falling below 99% row validity is classified by the harness's **attribution cascade** into one of four mechanism buckets so you can choose the right fix path without reading Rust source code.

Each attributed row also carries a **trigger label** naming the exact cascade rule that fired. Two rules can map to the same mechanism via different paths (for example, `format_diversity` fires both when the predicted type matches the expected type but the regex rejects values, and when the predicted type is in the right broad family but picks the wrong subtype).

## Reading the Per-Mechanism Breakdown Table

| Mechanism | Failing columns | Datasets affected |
|---|---|---|
| `enum_overfit` | 2 | 1 |
| `format_diversity` | 5 | 3 |
| `misclassification` | 9 | 4 |
| `code_vs_canonical` | 4 | 2 |
| `unknown` | 0 | 0 |
| `no_gt` | 1 | 1 |

- **Failing columns:** total `(dataset, column)` pairs attributed to this bucket.
- **Datasets affected:** distinct datasets containing at least one column in this bucket.

The `unknown` bucket is the cascade's safety net: any non-zero count indicates a gap in the attribution rules that needs a new handler. The `no_gt` bucket counts columns lacking a ground-truth label in their `.gt.yaml` sidecar (curation coverage gaps rather than model or validator failures).

## Mechanism Buckets

### `enum_overfit`

**Definition:** The model predicted the right type, but the validator's closed enum constraint omits valid real-world values present in the data.

**Trigger conditions:**

- Predicted type equals expected type.
- At least one reject row carries `constraint_failed: enum`.

**Example:** A `Currency` column correctly predicted as `finance.currency.currency_code`, where the dataset contains `XOF` (West African CFA franc) and the validator's allowlist omits it.

**Fix path:**

1. Inspect the rejected values. If they are genuine members of the predicted type, widen the enum in the relevant `labels/definitions_*.yaml` file and add regression tests.
2. If the rejected values are typos or noise, treat them as source data quality defects rather than widening the validator.
3. Guard against over-correction: under the Precision Principle, an enum that accepts everything validates nothing.

### `format_diversity`

**Definition:** The model identified the right broad family (date, timestamp, currency, and so on) but disagreed on the exact sub-format. Either the predicted subtype is right and its regex is too narrow (`path-a-pattern`), or the model selected a sibling subtype in the same broad family (`path-b-prefix`).

**Trigger conditions:**

- **`path-a-pattern`:** predicted type equals expected type, a `SEMANTIC_TYPE` pattern reject is present, and the column name is not in the code-vs-canonical seam table.
- **`path-b-prefix`:** predicted type differs from expected type, but both share the same broad-type prefix (the first segment before `.`), such as predicting `datetime.timestamp.iso_8601` against `datetime.timestamp.sql_standard`.

**Example:** `nyc_taxi.tpep_pickup_datetime` holds SQL-standard timestamps (`2024-01-01 00:57:55`). When the model predicts `datetime.timestamp.iso_8601`, both share the `datetime` prefix and trigger `path-b-prefix`.

**Fix path:**

1. **Path A (narrow validator pattern):** widen the regex in the relevant `labels/definitions_*.yaml` file to cover the valid format variant and add a regression case under `crates/finetype-core/tests/`.
2. **Path B (wrong subtype in the right family):** check whether training data under-represents the variant and add a minimal example CSV under `eval/datasets/validate_corpus/csv/` for tracking.
3. Verify each variant is genuinely valid before widening patterns.

### `misclassification`

**Definition:** The model predicted a type in the wrong broad domain and the validator caught it, without matching subtype drift (`format_diversity`) or a code-vs-canonical seam (`code_vs_canonical`).

**Trigger conditions:**

- Predicted type differs from expected type.
- At least one `SEMANTIC_TYPE` reject is present.
- Earlier cascade rules did not fire: predicted and expected types belong to different broad families, and neither side is in the code-typed allowlist.

**Example:** A `Photo` column containing URLs predicted as `representation.text.plain_text` against expected `technology.internet.url`.

**Fix path:**

1. Prefer retraining or data fixes over adding ad-hoc disambiguation rules unless the failure is a value-determinable precision guard (see [REAL_FILE_LOOP.md](REAL_FILE_LOOP.md) for current rule-vs-retrain policy).
2. Check prediction confidence: low confidence usually indicates thin training coverage for the expected type.
3. High-confidence wrong predictions point to contaminated training examples.
4. Do not reintroduce a previously removed header hint without running a full ablation.

### `code_vs_canonical`

**Definition:** A column carries short-form codes where canonical names were expected, or vice versa. For example, a `Country` column holding `US`/`GB`/`FR` against `geography.location.country`, or paired columns like `oecd_employment.REF_AREA` (ISO-3 codes) beside `Reference area` (full names).

**Trigger conditions:**

- **`path-a-pattern`:** predicted type equals expected type, a `SEMANTIC_TYPE` pattern reject is present, and the column name appears in the seam table (`country`, `nationality`, `language`, `gender`, `blood_type`, and similar).
- **`path-b-codetype`:** predicted type differs from expected type, and exactly one side (predicted XOR expected) belongs to `CODE_TYPED_LABELS` (the curated allowlist of short-form code types such as `country_code`, `swift_bic`, `currency_code`, `cpt`, `loinc`).

**Example:** `fifa_players.Value` contains strings like `€110.5M` and `€565K`. Ground truth is `representation.text.plain_text` because the `M`/`K` suffix breaks plain numeric parsing, while the model predicts `finance.currency.amount` (in the allowlist), triggering `path-b-codetype`.

**Fix path:**

1. **Paired columns (`REF_AREA` / `Reference area`):** settle the schema expectation upstream (accept canonical text as text, or define a type that intentionally covers both shapes).
2. **Allowlist tuning:** if a label should or should not sit in `CODE_TYPED_LABELS`, update `crates/finetype-eval/src/bin/validate_corpus.rs` and re-run the `vci3_code_typed_*` tests.
3. **Value-shape signals:** where label-only signals cannot separate the case, plumb value-shape evidence into `RejectRow` (currently the cascade inspects labels and reject metadata only).

## Maintaining the Attribution Fixture

The validate-corpus report is diagnostic; fixes happen upstream in the model, taxonomy, validator, ground-truth curation, or cascade rules. Investigate and open a follow-up issue when:

- A bucket count shifts unexpectedly between runs (for example, `enum_overfit` jumping after a taxonomy or model change).
- A `(dataset, column)` row changes mechanism between runs. The regression fixture (`eval/datasets/validate_corpus_expected_attributions.yaml`) locks expected attributions so `vci3_fixture_attribution_regression_match` catches drift in CI.
- Any row lands in `unknown`, indicating a missing cascade handler.
- A row carries `pending_escalation: true` in the fixture, meaning its attribution is held open pending an upstream fix.

Update the fixture in the same pull request whenever an upstream fix changes a column's attribution.

### Fixture flags

`pending_escalation` and `expect_no_attribution` make opposite claims about whether the report attributes a column, and `compare_to_fixture` enforces both:

| Flag | Claim | Fails when |
|---|---|---|
| `pending_escalation: true` | The report attributes this column, and its mechanism is not compared | The report stops attributing the column (stale carve-out) |
| `expect_no_attribution: true` | The column is absent from the report's failing columns | The report attributes the column under any mechanism |
| Neither | The mechanism is compared whenever the report attributes the column | The reported mechanism differs from `expected_mechanism` |

Resolve stale `pending_escalation` carve-outs against the current report (either setting the active mechanism or switching to `expect_no_attribution: true`) so regressions cannot hide behind an obsolete carve-out. A row with neither flag whose column no longer fails stays dormant and still fails if the column regresses under a different mechanism.

### Re-locking a fixture row

When a row legitimately moves to a new mechanism on a later report, use the `relock` subcommand rather than editing `expected_mechanism` and `superseded_mechanism` by hand:

```bash
cargo run -p finetype-eval --bin validate-corpus -- relock \
  --row <dataset>:<column> \
  --row <dataset2>:<column2>
```

`relock` reads the replacement mechanism from `eval/eval_output/validate_corpus.md` (override with `--report`, or pass `--mechanism <label>` for a single row without a report), copies the previous `expected_mechanism` into `superseded_mechanism`, writes a dated rationale naming the old mechanism, new mechanism, and report trigger, and preserves comments and untouched rows. It rejects no-op moves, unknown mechanisms, empty reports, `pending_escalation: true` rows, and `expect_no_attribution: true` rows. Pass `--rationale "..."` for custom prose, `--keep-rationale` to retain existing text, or `--dry-run` to preview changes.

Because `vci3_fixture_superseded_mechanism_recorded` checks only the current file (presence, valid mechanism, and inequality with `expected_mechanism`) without inspecting git history, using `validate-corpus relock` keeps `superseded_mechanism` accurate.

## Further Reading

- [`crates/finetype-eval/src/bin/validate_corpus.rs`](../crates/finetype-eval/src/bin/validate_corpus.rs): cascade implementation and rule doc comments.
- [`eval/datasets/validate_corpus_expected_attributions.yaml`](../eval/datasets/validate_corpus_expected_attributions.yaml): regression fixture.
- `eval/datasets/validate_corpus/*.gt.yaml`: per-dataset ground-truth sidecars (each file's `notes:` field explains its curation rationale).
