# Confusion breakdowns for types that look alike

Some types are hard to tell apart because their values share a shape: a Unix timestamp in seconds, milliseconds, microseconds or nanoseconds is a run of digits, and so is an ordinary integer. A confusion breakdown counts, for each true type in such a group, which label finetype gave each of its columns.

Each group has its own directory here. The epoch group is the first.

| Group | Directory | Members |
|---|---|---|
| Epoch units | `epoch/` | `datetime.epoch.unix_seconds`, `datetime.epoch.unix_milliseconds`, `datetime.epoch.unix_microseconds`, `datetime.timestamp.epoch_nanoseconds`, and `representation.numeric.integer_number` as the look-alike that is not a timestamp |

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

## Adding a group

Write a seeded generator under `scripts/` that produces `eval/confusion/<group>/manifest.csv` (the 7-column format `eval/profile_eval.sh` reads) and its data, run `eval/confusion/run.sh <group>` on a release binary, and add a section here saying what the figures show and whether they are fit to publish.
