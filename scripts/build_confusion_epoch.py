#!/usr/bin/env python3
"""Build the epoch confusion fixture under eval/confusion/epoch/.

The fixture is the input to the epoch-unit confusion measurement
(eval/confusion/run.sh epoch). It writes one single-column CSV per column,
so no column has siblings to borrow context from, and a 7-column manifest in
the format eval/profile_eval.sh reads.

Members (30 columns each, 100 values per column):

- datetime.epoch.unix_seconds       10-digit seconds
- datetime.epoch.unix_milliseconds  13-digit milliseconds
- datetime.epoch.unix_microseconds  16-digit microseconds
- datetime.timestamp.epoch_nanoseconds  19-digit nanoseconds
- representation.numeric.integer_number  integers that are not timestamps,
  that is: 10-, 13-, 16- and 19-digit identifiers whose digit count matches
  an epoch unit, identifiers of 9 to 19 digits mixed in one column, and
  counts. Sequential row numbers are left out: the taxonomy has a type for
  them (representation.identifier.increment), so they are not plain integers

Every column is headed `value`, so the measurement shows what the values
alone separate. The instants fall between 2001-09-09 (1,000,000,000 s, the
first ten-digit second, which the unix_seconds validation pattern needs) and
2033-05-18 (2,000,000,000 s), a sub-range of the ten-digit span that runs to
2286 and keeps the dates plausible; a column covers a window drawn from a minute up to a decade, and
each sub-second column carries whole-second values (trailing zeros, as
exports that upscale seconds do) with probability 1/3.

Alongside the manifest it writes strata.csv, which names each column's
stratum (whole_seconds or sub_second_digits for the sub-second units,
seconds, or the integer kind), so eval/confusion/run.sh can break the
results down by it.

The generator is seeded, so re-running it rewrites identical files.

Usage:
    python3 scripts/build_confusion_epoch.py
"""
import csv
import random
from pathlib import Path

SEED = 20261205
COLUMNS_PER_MEMBER = 30
ROWS = 100

LO = 1_000_000_000  # 2001-09-09T01:46:40Z, first 10-digit second
HI = 2_000_000_000  # 2033-05-18T03:33:20Z

REPO = Path(__file__).resolve().parent.parent
OUT = REPO / "eval" / "confusion" / "epoch"

WINDOWS = [60, 3_600, 86_400, 30 * 86_400, 365 * 86_400, 3_650 * 86_400]

EPOCH_MEMBERS = [
    ("unix_seconds", "datetime.epoch.unix_seconds", 1),
    ("unix_milliseconds", "datetime.epoch.unix_milliseconds", 1_000),
    ("unix_microseconds", "datetime.epoch.unix_microseconds", 1_000_000),
    ("epoch_nanoseconds", "datetime.timestamp.epoch_nanoseconds", 1_000_000_000),
]


def epoch_column(rng: random.Random, scale: int) -> tuple[list[str], str]:
    window = rng.choice(WINDOWS)
    start = rng.randint(LO, HI - window - 1)
    whole_seconds = scale > 1 and rng.random() < 1 / 3
    sorted_like_a_log = rng.random() < 0.5
    secs = [rng.randint(start, start + window) for _ in range(ROWS)]
    if sorted_like_a_log:
        secs.sort()
    values = []
    for s in secs:
        sub = 0 if whole_seconds or scale == 1 else rng.randrange(scale)
        values.append(str(s * scale + sub))
    if scale == 1:
        stratum = "seconds"
    else:
        stratum = "whole_seconds" if whole_seconds else "sub_second_digits"
    return values, stratum


def integer_column(rng: random.Random, kind: str) -> list[str]:
    if kind == "id_mixed":
        lengths = [rng.randint(9, 19) for _ in range(ROWS)]
        return [str(rng.randint(10 ** (n - 1), 10**n - 1)) for n in lengths]
    if kind == "count":
        top = rng.choice([10, 100, 1_000, 100_000])
        return [str(rng.randint(0, top)) for _ in range(ROWS)]
    digits = int(kind.removeprefix("id_"))
    return [str(rng.randint(10 ** (digits - 1), 10**digits - 1)) for _ in range(ROWS)]


INTEGER_KINDS = ["id_mixed"] * 5 + ["count"] * 5 + ["id_10", "id_13", "id_16", "id_19"] * 5


def write_column(path: Path, values: list[str]) -> None:
    with path.open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["value"])
        for v in values:
            w.writerow([v])


def main() -> None:
    rng = random.Random(SEED)
    data = OUT / "data"
    data.mkdir(parents=True, exist_ok=True)
    for old in data.glob("*.csv"):
        old.unlink()

    rows = []
    strata = []

    def add(dataset: str, label: str, values: list[str], stratum: str) -> None:
        path = data / f"{dataset}.csv"
        write_column(path, values)
        rel = path.relative_to(REPO).as_posix()
        rows.append([dataset, rel, "value", label, f"repo://{rel}", "internal", "2026-12-05"])
        strata.append([dataset, stratum])

    for short, label, scale in EPOCH_MEMBERS:
        for i in range(COLUMNS_PER_MEMBER):
            add(f"epoch_{short}_{i:02d}", label, *epoch_column(rng, scale))

    assert len(INTEGER_KINDS) == COLUMNS_PER_MEMBER
    for i, kind in enumerate(INTEGER_KINDS):
        add(
            f"epoch_integer_{kind}_{i:02d}",
            "representation.numeric.integer_number",
            integer_column(rng, kind),
            kind,
        )

    with (OUT / "manifest.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["dataset", "file_path", "column_name", "gt_label", "source_url", "licence", "fetched_date"])
        w.writerows(rows)
    with (OUT / "strata.csv").open("w", newline="") as f:
        w = csv.writer(f, lineterminator="\n")
        w.writerow(["dataset", "stratum"])
        w.writerows(strata)
    print(f"wrote {len(rows)} columns to {OUT.relative_to(REPO)}")


if __name__ == "__main__":
    main()
