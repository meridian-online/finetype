# Confusion breakdowns for types that look alike

Some types are hard to tell apart because their values share a shape: a Unix timestamp in seconds, milliseconds, microseconds or nanoseconds is a run of digits, and so is an ordinary integer. A confusion breakdown counts, for each true type in such a group, which label finetype gave each of its columns.

Each group has its own directory here.

| Group | Directory | Members |
|---|---|---|
| Epoch units | `epoch/` | `datetime.epoch.unix_seconds`, `datetime.epoch.unix_milliseconds`, `datetime.epoch.unix_microseconds`, `datetime.timestamp.epoch_nanoseconds`, and `representation.numeric.integer_number` as the look-alike that is not a timestamp |
| ISO 8601 vs RFC 3339 | `iso_rfc/` | `datetime.timestamp.iso_8601`, `datetime.timestamp.iso_8601_offset`, `datetime.timestamp.iso_seconds`, `datetime.timestamp.iso_space_zulu`, `datetime.timestamp.rfc_3339`, and `datetime.timestamp.sql_standard` as the zoneless space-separated look-alike |
| Day-first vs month-first dates | `dmy_mdy/` | `datetime.date.dmy_slash`, `datetime.date.mdy_slash`, `datetime.date.dmy_dash`, `datetime.date.mdy_dash` |
| Decimal comma vs decimal point | `decimal_separator/` | `representation.numeric.decimal_number`, `representation.numeric.decimal_number_comma`, and `representation.numeric.integer_number` as the plain-integer look-alike |

## How a group is measured

```bash
FINETYPE=/path/to/finetype eval/confusion/run.sh epoch
# or: make eval-confusion CONFUSION_GROUP=epoch FINETYPE=/path/to/finetype
```

`run.sh` profiles every column in the group's `manifest.csv` through `eval/profile_eval.sh`, the same profiling and ground-truth steps behind the headline profile eval, and scores them in DuckDB with `confusion.sql`. It profiles from an empty temporary directory with `FINETYPE_MODEL` unset, because finetype reads `./labels` and `./models/default` when they exist: run from a checkout, a release binary would measure the checkout's taxonomy instead of its own. The per-type tables in `eval/eval_output/report.md` come from the separate `eval-report` binary, which has drifted from that SQL; nothing here uses it.

Scoring is exact. A column is right only when its predicted label is its true label. The headline eval's leniency rules (any `datetime.timestamp.*` label satisfies any other, for example) are not applied, because they would count the confusions being measured as correct.

The run writes these files into the group's directory:

- **`confusion.csv`**: one row per (true type, predicted type) pair that occurred, with the number of columns and their share of the true type's columns.
- **`summary.csv`**: per true type, the number of columns, how many were labelled exactly right, that share (recall), and its 95% Wilson interval.
- **`by_stratum.csv`**: the same confusion split by a property the fixture generator chose for each column, when the group has a `strata.csv` naming it.
- **`provenance.txt`**: when it ran, the finetype version, the sha256 of the binary, of the manifest and of the fixture's data files and strata, the model's class count and the taxonomy's type count as finetype printed them, and the column count.

If any column fails to profile, or any later step fails, `run.sh` leaves the committed files untouched: it stages every output and moves them into place only once all have been written. A published breakdown therefore always covers the whole fixture, and its provenance always matches its figures.

## Epoch units

### Fit to publish

The figures in `epoch/confusion.csv` and `epoch/summary.csv` are fit to publish and to cite at the release tag that carries them. They were measured on the finetype 0.6.68 release binary (`finetype-v0.6.68-aarch64-apple-darwin.tar.gz` from the v0.6.68 GitHub release, archive sha256 `d245f8fb871995cc04daef240ca8a9cb5ca111743207914d9dc9f164370fe69b`, binary sha256 in `epoch/provenance.txt`), using its own 244-class model and 251-type taxonomy, with the SQL scoring described above, over 30 columns per member. Two runs gave identical results.

When citing them, say what the fixture is: synthetic columns, one per file, headed `value`. They measure what the values alone tell finetype, not how it does on a real table where a header such as `created_at_ms` also helps.

### What it shows (finetype 0.6.68)

| True type | Columns | Labelled right | Recall (95% interval) | Where the rest went |
|---|---|---|---|---|
| unix_seconds | 30 | 23 | 0.77 (0.59 to 0.88) | 7 integer_number |
| unix_milliseconds | 30 | 25 | 0.83 (0.66 to 0.93) | 5 integer_number |
| unix_microseconds | 30 | 21 | 0.70 (0.52 to 0.83) | 9 integer_number |
| epoch_nanoseconds | 30 | 22 | 0.73 (0.56 to 0.86) | 6 integer_number, 2 snowflake_id |
| integer_number | 30 | 25 | 0.83 (0.66 to 0.93) | 5 snowflake_id |

- **No epoch column was given the wrong unit.** Every epoch column finetype called a timestamp (91 of 120) got the right one. The mistake it makes is calling a timestamp a plain integer.
- **Whole-second values are the weak spot.** Among the sub-second columns, finetype got 18 of the 43 whose values all end in zeros (milliseconds, microseconds or nanoseconds upscaled from whole seconds) wrong: 17 called integers, 1 a snowflake ID. Of the 47 with real sub-second digits it got 4 wrong: 3 integers, 1 snowflake ID. These counts are in `epoch/by_stratum.csv`.
- **No integer column was called a timestamp.** Random identifiers with 10, 13, 16 or 19 digits, the counts of digits each epoch unit has, stayed integers or (for 19 digits) went to `technology.identifier.snowflake_id`, the taxonomy's 19-digit identifier type. That is a different confusion from this group's and is reported as it fell.

### The fixture

`scripts/build_confusion_epoch.py` writes it, seeded, so re-running the script rewrites identical files. Each member has 30 columns of 100 values, one column per CSV under `epoch/data/`, so no column has siblings to borrow context from.

- **Epoch columns** hold instants between 2001-09-09 (1,000,000,000 seconds, the first ten-digit second, which `unix_seconds` needs) and 2033-05-18 (2,000,000,000 seconds). That is a plausible sub-range of the ten-digit span, which runs to 2286. Each column covers a window drawn from a minute up to ten years; half are sorted as a log would be. The generator gives each sub-second column whole-second values with probability 1/3; this seed gave 43 of 90. `epoch/strata.csv` names each column's stratum.
- **Integer columns** are 5 columns each of 10-, 13-, 16- and 19-digit random identifiers, 5 columns mixing identifiers of 9 to 19 digits, and 5 columns of counts. Sequential row numbers are left out, because the taxonomy has a type for them (`representation.identifier.increment`) and finetype gives it.

### What it does not tell us

- How finetype does on real epoch columns, with their headers and sibling columns. A corpus sample with verified labels would answer that.
- Seconds before 2001-09-09 (nine digits), which `unix_seconds` does not validate by design.
- With 30 columns per member, each recall is known to within about ±0.15. A smaller difference between two members, or between two releases, is not shown by these figures.

## ISO 8601 vs RFC 3339

### Fit to publish

The figures in `iso_rfc/confusion.csv`, `iso_rfc/summary.csv` and `iso_rfc/by_stratum.csv` are fit to publish and to cite at the release tag that carries them. They were measured on the finetype 0.6.69 release binary (`finetype-v0.6.69-aarch64-apple-darwin.tar.gz` from the v0.6.69 GitHub release, archive sha256 `290520d522dcd0ce8a744aff4ec3dbfa646c0e34cd19292abe65e28e928a0242`, binary sha256 in `iso_rfc/provenance.txt`), using its own 244-class model and 253-type taxonomy, with the SQL scoring described above, over 30 columns per member. Two runs gave identical results.

When citing them, say what the fixture is: synthetic single-column files headed `value`, at whole-second precision, with `iso_8601_offset` split across colon, compact, hour-only and lower-case-`t` strata, and `rfc_3339` split across colon, compact, spaced and lower-case-`z` strata.

### What it shows (finetype 0.6.69)

| True type | Columns | Labelled right | Recall (95% interval) | Where the rest went |
|---|---|---|---|---|
| iso_8601 | 30 | 30 | 1.00 (0.89 to 1.00) | none |
| iso_8601_offset | 30 | 26 | 0.87 (0.70 to 0.95) | 2 iso_8601_millis_offset, 2 iso_seconds |
| iso_seconds | 30 | 30 | 1.00 (0.89 to 1.00) | none |
| iso_space_zulu | 30 | 30 | 1.00 (0.89 to 1.00) | none |
| rfc_3339 | 30 | 26 | 0.87 (0.70 to 0.95) | 3 alphanumeric_id, 1 unknown |
| sql_standard | 30 | 30 | 1.00 (0.89 to 1.00) | none |

- **No confusion between T and space, or between Z, numeric offsets and zoneless forms across the formats the deterministic reader covers.** Every column across the four fixed-shape members (`iso_8601`, `iso_seconds`, `iso_space_zulu`, `sql_standard`: 120 of 120) and every four-digit numeric-offset column (`iso_8601_offset` `colon_offset` and `compact_offset`: 20 of 20; `rfc_3339` `colon_offset`, `compact_offset` and `spaced_offset`: 25 of 25) was labelled exactly right.
- **Every miss falls in the three strata accepted by the validation rules but not read by the datetime format reader.** In `iso_rfc/by_stratum.csv`, all 8 misses occur where the format reader returns nothing and classification falls back to the model: `iso_8601_offset` with lower-case `t` (`lowercase_t`: 3 right, 2 `iso_8601_millis_offset`), `iso_8601_offset` with a two-digit hour-only offset (`short_offset`: 3 right, 2 `iso_seconds`), and `rfc_3339` with lower-case `z` (`lowercase_z`: 1 right, 3 `representation.identifier.alphanumeric_id`, 1 `unknown`). Notably, the taxonomy's own grading treats all three of those forms (`t`, `+05` and `z`) as conforming, whereas the colonless (`+0530`) and spaced (` +05:30`) offsets that scored 100% are the forms it notes as non-standard.

### The fixture

`scripts/build_confusion_iso_rfc.py` writes it, seeded, so re-running the script rewrites identical files. Each of the six members of the separator (`T` vs space) by timezone (`Z`, numeric offset, none) grid has 30 columns of 100 whole-second values between 2001-09-09 and 2033-05-18, one column per CSV under `iso_rfc/data/`, headed `value`. Each column is sorted like a log with probability 1/2; this seed gave 81 of 180.

- **`iso_8601`, `iso_seconds`, `iso_space_zulu`, `sql_standard`** hold 30 canonical columns each (`canonical`).
- **`iso_8601_offset`** is split across `colon_offset` (15, `+05:30`), `compact_offset` (5, `+0530`), `short_offset` (5, `+05`) and `lowercase_t` (5, `2024-01-15t10:30:00+05:30`).
- **`rfc_3339`** is split across `colon_offset` (15, `2024-01-15 10:30:00+05:30`), `compact_offset` (5, `+0530`), `spaced_offset` (5, ` +05:30`) and `lowercase_z` (5, `2024-01-15 10:30:00z`).

### What it does not tell us

- Fractional-second `T`-separated timestamps (`iso_8601_milliseconds`, `iso_8601_microseconds`, `iso_8601_millis_offset`, `iso_8601_micros_offset`), which are separate taxonomy types.
- Other forms accepted by the offset validation rules and not stratified here, such as one-digit-hour offsets on `iso_8601_offset` (`+5:30`), a space before `Z` or `z` on `rfc_3339` (`2024-01-15 10:30:00 Z`), and fractional-second `rfc_3339` values (where a non-six-digit fraction, a trailing `Z`/`z`, or a space before the offset is not read by the format reader, while 6 fractional digits with a tight four-digit numeric offset such as `2024-01-15 10:30:00.123456+05:30` route to `datetime.timestamp.sql_microseconds_offset`).
- Columns that mix several timestamp formats in one column (where the format reader's 95% threshold is not met).
- Performance on real tables with column headers and sibling context.
- Changes that landed after v0.6.69 (such as post-date-veto fallback changes that may move where unread forms like `lowercase_z` land), which are not reflected until re-measured on a later release tag.

## Day-first vs month-first dates

### Fit to publish

The figures in `dmy_mdy/confusion.csv`, `dmy_mdy/summary.csv` and `dmy_mdy/by_stratum.csv` are fit to publish and to cite at the release tag that carries them, provided the unambiguous and ambiguous strata are reported separately. They were measured on the finetype 0.6.69 release binary (`finetype-v0.6.69-aarch64-apple-darwin.tar.gz` from the v0.6.69 GitHub release, archive sha256 `290520d522dcd0ce8a744aff4ec3dbfa646c0e34cd19292abe65e28e928a0242`, binary sha256 in `dmy_mdy/provenance.txt`), using its own 244-class model and 253-type taxonomy, with the SQL scoring described above, over 30 columns per member. Two runs gave identical results.

Do not publish the unstratified `summary.csv` recall alone: 10 of each member's 30 columns contain only dates with day 12 or under, where day-first and month-first values are indistinguishable from values alone. Cite the unambiguous and ambiguous strata from `dmy_mdy/by_stratum.csv` together.

### What it shows (finetype 0.6.69)

| True type | Columns | Labelled right | Recall (95% interval) | Where the rest went |
|---|---|---|---|---|
| dmy_slash | 30 | 30 | 1.00 (0.89 to 1.00) | none |
| mdy_slash | 30 | 20 | 0.67 (0.49 to 0.81) | 10 dmy_slash (all in `ambiguous_day_le_12`) |
| dmy_dash | 30 | 30 | 1.00 (0.89 to 1.00) | none |
| mdy_dash | 30 | 20 | 0.67 (0.49 to 0.81) | 10 dmy_dash (all in `ambiguous_day_le_12`) |

- **Every unambiguous column was labelled right (80 of 80).** Across all four members, finetype got 15 of 15 on `unambiguous_dense` and 5 of 5 on `unambiguous_sparse`, where only 1 to 3 of the 100 rows carry a day above 12. No slash column was confused with a dash column.
- **When every date has day 12 or under, finetype defaults to day-first.** On `ambiguous_day_le_12`, the deterministic format reader returns nothing because the values carry no evidence of order, so the label stays with the model. In 0.6.69 the model picked `dmy_slash` on all 20 ambiguous slash columns (10 of 10 `dmy_slash`, 10 of 10 `mdy_slash`) and `dmy_dash` on all 20 ambiguous dash columns (10 of 10 `dmy_dash`, 10 of 10 `mdy_dash`). That is why `summary.csv` reads 1.00 for day-first and 0.67 for month-first: the entire gap comes from the 10 genuinely ambiguous columns per member.

### The fixture

`scripts/build_confusion_dmy_mdy.py` writes it, seeded, so re-running the script rewrites identical files. Each of the four members (`dmy_slash`, `mdy_slash`, `dmy_dash`, `mdy_dash`) has 30 single-column CSVs of 100 zero-padded four-digit-year dates under `dmy_mdy/data/`, headed `value`, split into three strata in `dmy_mdy/strata.csv`:

- **`unambiguous_dense` (15 columns per member):** calendar dates drawn across 90 days to 10 years, with at least 20 rows having day above 12.
- **`unambiguous_sparse` (5 columns per member):** 97 to 99 rows with day 1 to 12, and 1 to 3 rows with day 13 to 28/30/31.
- **`ambiguous_day_le_12` (10 columns per member):** every row has day 1 to 12 and month 1 to 12 (each column either drawn uniformly or pinned to 1 to 3 fixed days of the month such as billing dates with probability 1/2; this seed gave 20 pinned and 20 uniform across the 40 columns).

### What it does not tell us

- Unpadded single-digit day or month fields (`1/5/2024`), two-digit years (`01/15/24`) or dot separators (`15.01.2024`).
- Columns that mix day-first and month-first rows in the same column.
- How headers or sibling columns affect ambiguous columns in real tables.
- Changes that landed after v0.6.69, which are not reflected until re-measured on a later release tag.

## Decimal comma vs decimal point

### Fit to publish

The figures in `decimal_separator/confusion.csv`, `decimal_separator/summary.csv` and `decimal_separator/by_stratum.csv` are fit to publish and to cite at the release tag that carries them, with the stratum caveats below. They were measured on the finetype 0.6.69 release binary (`finetype-v0.6.69-aarch64-apple-darwin.tar.gz` from the v0.6.69 GitHub release, archive sha256 `290520d522dcd0ce8a744aff4ec3dbfa646c0e34cd19292abe65e28e928a0242`, binary sha256 in `decimal_separator/provenance.txt`), using its own 244-class model and 253-type taxonomy, with the SQL scoring described above, over 30 columns per member. Two runs gave identical results.

When citing them, note both that every column is synthetic and headed `value`, and that the `ambiguous_three_digit_fraction` stratum (`1.234` vs `1,234`) is genuinely ambiguous between a three-decimal-place float and a single-group thousands integer of the opposite convention.

### What it shows (finetype 0.6.69)

| True type | Columns | Labelled right | Recall (95% interval) | Where the rest went |
|---|---|---|---|---|
| decimal_number | 30 | 19 | 0.63 (0.46 to 0.78) | 5 amount_nodecimal, 4 amount_accounting, 2 amount |
| decimal_number_comma | 30 | 25 | 0.83 (0.66 to 0.93) | 3 decimal_number, 2 unknown |
| integer_number | 30 | 30 | 1.00 (0.89 to 1.00) | none |

- **Plain decimals and plain integers separated cleanly.** Both `decimal_number` and `decimal_number_comma` scored 10 of 10 on `plain_unambiguous` (`3.14` vs `3,14`), and `integer_number` scored 30 of 30 with no confusion into either decimal type.
- **No point-decimal column was called a comma decimal, though grouped point numbers often went to currency types.** On `decimal_number`, 6 of 10 `grouped_with_fraction` columns (`1,234.56`) went to `finance.currency.amount_accounting` (4) or `finance.currency.amount` (2), and all 5 `grouped_whole_numbers` columns (`1,234` mixed with `1,234,567`) went to `finance.currency.amount_nodecimal`. Those currency types still read comma as thousands and point as decimal, so none inverted the separators, though exact-label scoring counts them wrong.
- **Period-grouped whole numbers with no comma are the silent-corruption risk in 0.6.69.** On `decimal_number_comma`, `grouped_with_fraction` (`1.234,56`) scored 10 of 10, but `grouped_whole_numbers` (`1.234` mixed with `1.234.567`, with no comma anywhere in the column) scored 0 of 5: 3 went to `decimal_number` (where single-dot values like `347.810` parse as 347.81 instead of 347,810, because at least half the rows in those columns had a single dot and passed `decimal_number`'s validator, so the below-50% validation veto did not fire) and 2 went to `unknown` (where more than half had two dots).
- **A single separator before three digits is always read as a decimal mark.** On `ambiguous_three_digit_fraction`, finetype called all 5 `1.234`-shaped columns `decimal_number` and all 5 `1,234`-shaped columns `decimal_number_comma`. That scores 5 of 5 for each member here because the fixture's ground truth is three-decimal-place floats, which also means a column of single-group thousands integers (`1,234` to `999,999` in English, or `1.234` to `999.999` in European) with no larger values and no fractional part would be misread by a factor of 1,000 from values alone.

### The fixture

`scripts/build_confusion_decimal_separator.py` writes it, seeded, so re-running the script rewrites identical files. Each of the three members has 30 single-column CSVs of 100 values under `decimal_separator/data/`, headed `value`, stratified in `decimal_separator/strata.csv`:

- **`decimal_number` and `decimal_number_comma` (mirror strata, 30 columns each):** `plain_unambiguous` (10, ungrouped with 1, 2 or 4 fractional digits), `grouped_with_fraction` (10, thousands-grouped with a decimal fraction, each column all-grouped with probability 1/2; this seed gave 4 point and 6 comma columns all-grouped, the rest mixed below and above 1,000), `grouped_whole_numbers` (5, thousands-grouped integers mixing single-group and multi-group values of at least 1,000,000) and `ambiguous_three_digit_fraction` (5, values from 1 to 999 with exactly three fractional digits).
- **`integer_number` (30 columns):** `small_counts` (10, 0 to 500), `signed_integers` (10, negative and positive up to 50,000) and `large_integers` (10, 6 to 8 digits without grouping).

### What it does not tell us

- Scientific notation (`6e-04`, `1.5E+10`), space-grouped numbers (`1 234,56`), or values carrying currency symbols.
- How finetype performs on real tables where column headers (such as `population` or `price_eur`) and sibling columns are present.
- Changes to grouped-number recovery that landed after v0.6.69, which are not reflected until re-measured on a later release tag.
- With 30 columns per member (and 5 to 10 per stratum), recall estimates carry wide confidence intervals; small differences between strata or releases need larger samples.

## Adding a group

Write a seeded generator under `scripts/` that produces `eval/confusion/<group>/manifest.csv` (the 7-column format `eval/profile_eval.sh` reads) and its data, run `eval/confusion/run.sh <group>` on a release binary, and add a section here saying what the figures show and whether they are fit to publish.
